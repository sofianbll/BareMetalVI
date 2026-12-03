//! Two contiguous ranges of an isolated render pass, in Metal child creation order.

use super::{
    Encoding, Metal, RenderPipeline, RenderState, SentRender, SubmitPool, clamped_scissor,
    frame_time, set_draw_bytes, set_if_changed,
};
use crate::resources::{Draw, DrawCall, Raster, RenderPass, Topology};
use baremetal_backend::resources::ParallelRenderProof;
use baremetal_core::switches::render_parallel::Mode as ParallelMode;
use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::*;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ParallelEncode {
    NotStarted,
    Encoded,
}

/// The caller owns the command buffer, its waits/signals and the commit. It supplies the plain
/// serial pass descriptor, with no pending encoder-specific fences, folded clear, or pass timing.
/// Only `NotStarted` permits serial fallback. On `Err`, do not commit this command buffer:
/// even without a draw, ending a parallel parent can have recorded an attachment load/store.
pub(super) fn try_encode_children(
    cb: &ProtocolObject<dyn MTLCommandBuffer>,
    desc: &MTLRenderPassDescriptor,
    pass: &RenderPass<'_, Metal>,
    proof: ParallelRenderProof,
    mode: ParallelMode,
) -> Result<ParallelEncode, String> {
    let ParallelRenderProof = proof;
    // shortcut: the host proves isolation, not shader effects; admit no production pipeline
    // until its construction carries a trusted proof of attachment-only access.
    try_encode_children_with(cb, desc, pass, mode, &[], |_, _| {})
}

#[derive(Clone, Copy)]
enum ChildPhase {
    Enter,
    End,
}

fn try_encode_children_with(
    cb: &ProtocolObject<dyn MTLCommandBuffer>,
    desc: &MTLRenderPassDescriptor,
    pass: &RenderPass<'_, Metal>,
    mode: ParallelMode,
    // Only pipelines known at construction to have no shader resources or other effects and
    // made for a single RGBA8Unorm color attachment, one sample, and no depth/stencil.
    target_only: &[&RenderPipeline],
    hook: impl Fn(usize, ChildPhase) + Send + Clone + 'static,
) -> Result<ParallelEncode, String> {
    if matches!(mode, ParallelMode::Off)
        || target_only.is_empty()
        || pass.draws.len() < 2
        || !cb.retainedReferences()
    {
        return Ok(ParallelEncode::NotStarted);
    }
    let device = cb.device();
    let Some(extent) = target_extent(desc, pass, &device) else {
        return Ok(ParallelEncode::NotStarted);
    };
    let plan = |d: &Draw<'_, Metal>| PlannedDraw::new(d, extent, target_only, &device);
    let (a, b) = pass.draws.split_at(pass.draws.len() / 2);
    let [Some(a), Some(b)] = [a, b].map(|draws| draws.iter().map(plan).collect::<Option<Vec<_>>>())
    else {
        return Ok(ParallelEncode::NotStarted);
    };

    if matches!(mode, ParallelMode::Check) {
        // Project the serial draw order and varying state from the original draws, not the
        // child planner. The Metal fixture checks the resulting pixels separately.
        let serial = pass.draws.iter().map(|d| {
            let DrawCall::Arrays {
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
            } = d.call
            else {
                return None;
            };
            let edges = d
                .state
                .scissor
                .map_or([0, 0, extent.0, extent.1], |s| clamped_scissor(s, extent));
            let args = [
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
                0,
            ];
            Some((
                Retained::as_ptr(&d.pipeline.pso) as *const u8 as usize,
                edges,
                args,
            ))
        });
        let children = a.iter().chain(&b).map(|p| {
            let (pso, s, args) = p.key();
            Some((pso, [s.x, s.y, s.x + s.width, s.y + s.height], args))
        });
        if !serial.eq(children) {
            tracing::warn!("metal: parallel render plan differs from serial draw order or state");
        }
        return Ok(ParallelEncode::NotStarted);
    }

    let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
        DispatchQoS::UserInitiated,
    ));
    let (done, join) = mpsc::channel();
    let hook_a = hook.clone();

    let Some(parent) = cb.parallelRenderCommandEncoderWithDescriptor(desc) else {
        return Ok(ParallelEncode::NotStarted);
    };
    let parent = Encoding::new(parent);
    // No draws until both children exist. On early return, the first child's guard ends it
    // before the parent's guard; their load/store may already be encoded, so no serial fallback.
    let first = ChildEncoder(Encoding::new(
        parent.renderCommandEncoder().ok_or("no render child 0")?,
    ));
    let second = ChildEncoder(Encoding::new(
        parent.renderCommandEncoder().ok_or("no render child 1")?,
    ));
    let draws = (a.len() + b.len()) as u64;
    queue.exec_async(move || {
        let result = encode_child(second, b, extent, hook, 1);
        let _ = done.send(result);
    });
    let first = encode_child(first, a, extent, hook_a, 0);
    let second = join.recv();
    parent.end();
    if first.is_err() || !matches!(second, Ok(Ok(()))) {
        return Err("parallel render child did not finish encoding".into());
    }
    frame_time::count(frame_time::Metric::Draws, draws);
    Ok(ParallelEncode::Encoded)
}

fn target_extent(
    desc: &MTLRenderPassDescriptor,
    pass: &RenderPass<'_, Metal>,
    device: &ProtocolObject<dyn MTLDevice>,
) -> Option<(usize, usize)> {
    let [color] = pass.color.as_slice() else {
        return None;
    };
    // `Texture` currently has no IOSurface import path; if one is added, reject those imports.
    let tex = &*color.texture.tex;
    let extent = (tex.width(), tex.height());
    let depth = desc.depthAttachment();
    let stencil = desc.stencilAttachment();
    if pass.depth.is_some()
        || color.texture.target_layers != 1
        || tex.textureType() != MTLTextureType::Type2D
        || tex.pixelFormat() != MTLPixelFormat::RGBA8Unorm
        || tex.sampleCount() != 1
        || tex.mipmapLevelCount() != 1
        || tex.arrayLength() != 1
        || tex.depth() != 1
        || !std::ptr::eq(&*tex.device(), device)
        || !matches!(tex.storageMode(), MTLStorageMode::Shared | MTLStorageMode::Private)
        || !tex.usage().contains(MTLTextureUsage::RenderTarget)
        || tex.hazardTrackingMode() == MTLHazardTrackingMode::Untracked
        || tex.parentTexture().is_some()
        || tex.buffer().is_some()
        || tex.heap().is_some()
        || extent.0 == 0
        || extent.1 == 0
        || desc.renderTargetArrayLength() > 1
        || (desc.renderTargetWidth(), desc.renderTargetHeight()) != extent
        || depth.texture().is_some()
        || depth.resolveTexture().is_some()
        || stencil.texture().is_some()
        || stencil.resolveTexture().is_some()
        || desc.visibilityResultBuffer().is_some()
        || desc.rasterizationRateMap().is_some()
        // SAFETY: slot 0 is where the serial descriptor would attach its counter buffer.
        || unsafe { desc.sampleBufferAttachments().objectAtIndexedSubscript(0) }
            .sampleBuffer().is_some()
    {
        return None;
    }

    let colors = desc.colorAttachments();
    // SAFETY: Metal has eight color attachment slots.
    let a = unsafe { colors.objectAtIndexedSubscript(0) };
    let bound = a.texture()?;
    if !std::ptr::eq(&*bound, tex)
        || a.level() != 0
        || a.slice() != 0
        || a.depthPlane() != 0
        || a.storeAction() != MTLStoreAction::Store
        || a.storeActionOptions() != MTLStoreActionOptions::None
        || a.resolveTexture().is_some()
        || (1..8).any(|i| {
            // SAFETY: Metal has eight color attachment slots.
            let extra = unsafe { colors.objectAtIndexedSubscript(i) };
            extra.texture().is_some() || extra.resolveTexture().is_some()
        })
    {
        return None;
    }
    match (color.clear, a.loadAction()) {
        (None, MTLLoadAction::Load) => Some(extent),
        (Some(expected), MTLLoadAction::Clear) => {
            let MTLClearColor {
                red,
                green,
                blue,
                alpha,
            } = a.clearColor();
            (expected.iter().all(|v| v.is_finite()) && expected == [red, green, blue, alpha])
                .then_some(extent)
        }
        _ => None,
    }
}

struct PlannedDraw {
    pso: RenderState,
    scissor: MTLScissorRect,
    args: [u32; 5],
}

impl PlannedDraw {
    fn new(
        d: &Draw<'_, Metal>,
        extent: (usize, usize),
        target_only: &[&RenderPipeline],
        device: &ProtocolObject<dyn MTLDevice>,
    ) -> Option<Self> {
        let p = d.pipeline;
        if !target_only.iter().any(|&known| std::ptr::eq(p, known))
            || !std::ptr::eq(&*p.pso.device(), device)
            || d.topology != Topology::Triangles
            || p.raster != Raster::default()
            || p.cull != Some(MTLCullMode::None)
            || p.depth.is_some()
            || p.stencil
            || p.mesh.is_some()
            || p.targetless
            || p.object_static.is_some()
            || p.vs_static.is_some()
            || p.ps_static.is_some()
            || d.indirect.is_some()
            || d.count.is_some()
            || d.index_buffer.is_some()
            || !d.vertex_buffers.is_empty()
            || !d.resources.is_empty()
            || !d.root.0.is_empty()
            || d.fragment_root.is_some()
            || d.object_root.is_some()
            || d.heaps.resource.is_some()
            || d.heaps.sampler.is_some()
            || d.heap_access.all_stages != 0
            || d.heap_access.all_writes
            || !d.heap_access.ranges.is_empty()
            || d.state.viewport.is_some()
            || d.state.quad_sample_mask.is_some()
            || d.state.stencil_ref != 0
            || d.state.blend_factor != [0.0; 4]
        {
            return None;
        }
        let DrawCall::Arrays {
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
        } = d.call
        else {
            return None;
        };
        first_vertex.checked_add(vertex_count.checked_sub(1)?)?;
        first_instance.checked_add(instance_count.checked_sub(1)?)?;
        let [l, t, r, b] = d
            .state
            .scissor
            .map_or([0, 0, extent.0, extent.1], |s| clamped_scissor(s, extent));
        if r <= l || b <= t {
            return None;
        }
        Some(Self {
            pso: p.pso.clone(),
            scissor: MTLScissorRect {
                x: l,
                y: t,
                width: r - l,
                height: b - t,
            },
            args: [
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
                0,
            ],
        })
    }

    fn key(&self) -> (usize, MTLScissorRect, [u32; 5]) {
        (
            Retained::as_ptr(&self.pso) as *const u8 as usize,
            self.scissor,
            self.args,
        )
    }
}

struct ChildEncoder(Encoding<ProtocolObject<dyn MTLRenderCommandEncoder>>);

// SAFETY: Metal permits moving a child of a parallel render encoder to another thread. This
// wrapper is private and owns that child exclusively; neither its parent nor the buffer moves.
unsafe impl Send for ChildEncoder {}

fn encode_child(
    ChildEncoder(e): ChildEncoder,
    draws: Vec<PlannedDraw>,
    (width, height): (usize, usize),
    hook: impl Fn(usize, ChildPhase),
    child: usize,
) -> std::thread::Result<()> {
    let _pool = SubmitPool::push();
    catch_unwind(AssertUnwindSafe(move || {
        hook(child, ChildPhase::Enter);
        e.setCullMode(MTLCullMode::None);
        e.setFrontFacingWinding(MTLWinding::Clockwise);
        e.setTriangleFillMode(MTLTriangleFillMode::Fill);
        e.setDepthClipMode(MTLDepthClipMode::Clip);
        e.setDepthBias_slopeScale_clamp(0.0, 0.0, 0.0);
        e.setBlendColorRed_green_blue_alpha(0.0, 0.0, 0.0, 0.0);
        e.setViewport(MTLViewport {
            originX: 0.0,
            originY: 0.0,
            width: width as f64,
            height: height as f64,
            znear: 0.0,
            zfar: 1.0,
        });
        let mut sent = SentRender::default();
        for d in draws {
            let (pso, scissor, args) = d.key();
            if set_if_changed(&mut sent.pso, pso) {
                e.setRenderPipelineState(&d.pso);
            }
            if set_if_changed(&mut sent.scissor, scissor) {
                e.setScissorRect(scissor);
            }
            set_draw_bytes(&e, &args, 0);
            let [vertices, instances, first, base_instance, _] = args;
            // SAFETY: direct draws with checked scalar arguments, no resource bindings.
            unsafe {
                e.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    MTLPrimitiveType::Triangle,
                    first as usize,
                    vertices as usize,
                    instances as usize,
                    base_instance as usize,
                )
            };
        }
        e.end();
        hook(child, ChildPhase::End);
    }))
}

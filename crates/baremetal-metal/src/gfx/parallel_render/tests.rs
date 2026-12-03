use super::*;
use crate::backend::{ComputeBackend, HeapAccess, Heaps, RootArgs};
use crate::gfx::{FLIGHTS_IN_TESTS, Texture};
use crate::resources::{ColorTarget, DrawState, Format, ResourceBackend, TextureDesc};
use objc2_foundation::NSString;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const SIZE: usize = 8;
const CLEAR: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

#[test]
fn parallel_children_follow_creation_order_even_when_the_second_finishes_first() {
    check_parallel_children(Some(CLEAR), [0, 0, 255, 255]);
}

#[test]
fn parallel_children_load_and_preserve_pixels_outside_both_scissors() {
    check_parallel_children(None, [7; 4]);
}

fn check_parallel_children(clear: Option<[f64; 4]>, untouched: [u8; 4]) {
    let _flight = FLIGHTS_IN_TESTS.read().unwrap_or_else(|e| e.into_inner());
    let _pool = SubmitPool::push();
    let metal = Metal::new().expect("Metal device").with_private_targets(0);
    let queue = metal.create_queue().unwrap();
    let color = TextureDesc {
        render_target: true,
        ..TextureDesc::d2(Format::Rgba8Unorm, SIZE, SIZE)
    };
    let serial = metal.create_texture(&color).unwrap();
    let parallel = metal.create_texture(&color).unwrap();
    let pipelines = solid_pipelines(&metal);
    let target_only = [&pipelines[0], &pipelines[1]];
    let initial = [7; SIZE * SIZE * 4];
    for target in [&serial, &parallel] {
        metal.upload_texture(target, 0, 0, &initial, SIZE * 4, 0);
    }

    let serial_cb = metal.new_command_buffer(&queue).unwrap();
    metal
        .encode_render(
            &serial_cb,
            &pass(&serial, target_only, clear),
            false,
            None,
            &mut vec![],
            None,
            Default::default(),
        )
        .unwrap();
    finish(&serial_cb);

    // Both refusals leave the destination untouched, even when the descriptor would clear it.
    let pass = pass(&parallel, target_only, clear);
    let descriptor = descriptor(&parallel, clear);
    let check_cb = metal.new_command_buffer(&queue).unwrap();
    assert_eq!(
        try_encode_children(
            &check_cb,
            &descriptor,
            &pass,
            ParallelRenderProof,
            ParallelMode::On
        ),
        Ok(ParallelEncode::NotStarted),
        "a pipeline without a trusted shader proof must not be encoded"
    );
    assert_eq!(
        try_encode_children_with(
            &check_cb,
            &descriptor,
            &pass,
            ParallelMode::Check,
            &target_only,
            |_, _| panic!("check must not open child encoders"),
        ),
        Ok(ParallelEncode::NotStarted),
    );
    finish(&check_cb);
    assert_eq!(pixels(&metal, &parallel), initial);

    let failed = metal.new_command_buffer(&queue).unwrap();
    assert!(
        try_encode_children_with(
            &failed,
            &descriptor,
            &pass,
            ParallelMode::On,
            &target_only,
            |child, phase| {
                if matches!((child, phase), (1, ChildPhase::Enter)) {
                    panic!("injected child failure");
                }
            },
        )
        .is_err()
    );
    assert_eq!(failed.status(), MTLCommandBufferStatus::NotEnqueued);
    drop(failed);
    assert_eq!(pixels(&metal, &parallel), initial);

    let (a_entered, a_arrived) = mpsc::channel();
    let (b_ended, b_done) = mpsc::channel();
    let arrivals = Arc::new((Mutex::new(a_arrived), Mutex::new(b_done)));
    let hook = move |child, phase| match (child, phase) {
        (0, ChildPhase::Enter) => {
            a_entered.send(std::thread::current().id()).unwrap();
            arrivals
                .1
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        (1, ChildPhase::Enter) => assert_ne!(
            arrivals
                .0
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap(),
            std::thread::current().id(),
            "each active child must be on its own thread"
        ),
        (1, ChildPhase::End) => b_ended.send(()).unwrap(),
        _ => {}
    };
    let parallel_cb = metal.new_command_buffer(&queue).unwrap();
    assert_eq!(
        try_encode_children_with(
            &parallel_cb,
            &descriptor,
            &pass,
            ParallelMode::On,
            &target_only,
            hook
        ),
        Ok(ParallelEncode::Encoded),
    );
    assert_eq!(parallel_cb.status(), MTLCommandBufferStatus::NotEnqueued);
    finish(&parallel_cb);

    let got = pixels(&metal, &parallel);
    let pixel = |x: usize, y: usize| &got[(y * SIZE + x) * 4..][..4];
    assert_eq!(
        pixel(1, 1),
        [0, 255, 0, 255],
        "only child 0 covers this pixel"
    );
    assert_eq!(
        pixel(7, 1),
        [255, 0, 0, 255],
        "only child 1 covers this pixel"
    );
    assert_eq!(pixel(4, 1), [255, 0, 0, 255], "child 1 wins in the overlap");
    assert_eq!(
        pixel(7, 7),
        untouched,
        "pixel outside both scissors retains the pass load value"
    );
    assert_eq!(got, pixels(&metal, &serial));
}

fn pass<'a>(
    target: &'a Texture,
    pipelines: [&'a RenderPipeline; 2],
    clear: Option<[f64; 4]>,
) -> RenderPass<'a, Metal> {
    RenderPass {
        color: vec![ColorTarget {
            texture: target,
            clear,
        }],
        depth: None,
        draws: pipelines
            .into_iter()
            .zip([[0, 0, 6, 8], [3, 0, 8, 6]])
            .map(|(pipeline, scissor)| Draw {
                pipeline,
                topology: Topology::Triangles,
                state: DrawState {
                    scissor: Some(scissor),
                    ..Default::default()
                },
                root: RootArgs::default(),
                fragment_root: None,
                object_root: None,
                heaps: Heaps::default(),
                heap_access: HeapAccess {
                    all_stages: 0,
                    all_writes: false,
                    ranges: &[],
                },
                resources: vec![],
                vertex_buffers: vec![],
                index_buffer: None,
                call: DrawCall::Arrays {
                    vertex_count: 3,
                    instance_count: 1,
                    first_vertex: 0,
                    first_instance: 0,
                },
                indirect: None,
                count: None,
            })
            .collect(),
        barrier_before: false,
    }
}

fn descriptor(target: &Texture, clear: Option<[f64; 4]>) -> Retained<MTLRenderPassDescriptor> {
    let d = MTLRenderPassDescriptor::new();
    d.setRenderTargetWidth(SIZE);
    d.setRenderTargetHeight(SIZE);
    // SAFETY: index 0 is inside the attachment array.
    let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(0) };
    a.setTexture(Some(&target.tex));
    if let Some([red, green, blue, alpha]) = clear {
        a.setLoadAction(MTLLoadAction::Clear);
        a.setClearColor(MTLClearColor {
            red,
            green,
            blue,
            alpha,
        });
    } else {
        a.setLoadAction(MTLLoadAction::Load);
    }
    a.setStoreAction(MTLStoreAction::Store);
    d
}

fn finish(cb: &ProtocolObject<dyn MTLCommandBuffer>) {
    let event = cb.device().newSharedEvent().unwrap();
    cb.encodeSignalEvent_value(ProtocolObject::from_ref(&*event), 1);
    cb.commit();
    cb.waitUntilCompleted();
    assert_eq!(cb.status(), MTLCommandBufferStatus::Completed);
    assert_eq!(event.signaledValue(), 1);
}

fn pixels(metal: &Metal, target: &Texture) -> [u8; SIZE * SIZE * 4] {
    let mut pixels = [0; SIZE * SIZE * 4];
    metal.read_texture(target, 0, 0, &mut pixels, SIZE * 4, 0);
    pixels
}

fn solid_pipelines(metal: &Metal) -> [RenderPipeline; 2] {
    // The test authorizes only these fabricated shaders: no buffers, textures, or other writes.
    let source = NSString::from_str(
        r#"
        #include <metal_stdlib>
        using namespace metal;
        vertex float4 test_fullscreen(uint i [[vertex_id]]) {
            return float4(i == 1 ? 3.0 : -1.0, i == 2 ? 3.0 : -1.0, 0.0, 1.0);
        }
        fragment float4 test_green() { return float4(0.0, 1.0, 0.0, 1.0); }
        fragment float4 test_red() { return float4(1.0, 0.0, 0.0, 1.0); }
        "#,
    );
    let library = metal
        .dev
        .newLibraryWithSource_options_error(&source, None)
        .unwrap();
    let vertex = library
        .newFunctionWithName(&NSString::from_str("test_fullscreen"))
        .unwrap();
    ["test_green", "test_red"].map(|name| {
        let desc = MTLRenderPipelineDescriptor::new();
        desc.setVertexFunction(Some(&vertex));
        let fragment = library
            .newFunctionWithName(&NSString::from_str(name))
            .unwrap();
        desc.setFragmentFunction(Some(&fragment));
        // SAFETY: index 0 is inside the attachment array.
        unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) }
            .setPixelFormat(MTLPixelFormat::RGBA8Unorm);
        RenderPipeline {
            pso: metal
                .dev
                .newRenderPipelineStateWithDescriptor_error(&desc)
                .unwrap(),
            depth: None,
            cull: Some(MTLCullMode::None),
            raster: Raster::default(),
            stencil: false,
            targetless: false,
            mesh: None,
            object_static: None,
            vs_static: None,
            ps_static: None,
        }
    })
}

use super::{Metal, ParallelRenderProof, Pass, PassSubmission, parallel_render};
use baremetal_core::switches::render_parallel::{Mode, config};
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLClearColor, MTLCommandBuffer, MTLLoadAction, MTLRenderPassDescriptor, MTLStoreAction,
    MTLTexture,
};

pub(super) fn encode_isolated(
    metal: &Metal,
    cb: &ProtocolObject<dyn MTLCommandBuffer>,
    work: &PassSubmission<'_, Metal>,
    proof: ParallelRenderProof,
) -> Result<bool, String> {
    let mode = config().children;
    if mode == Mode::Off
        || metal.trace_fails
        || metal.pass_timing.is_some()
        || metal.gate_stats.is_some()
        || !work.waits.is_empty()
    {
        return Ok(false);
    }
    let [Pass::Render(pass)] = work.passes else {
        return Ok(false);
    };
    let [color] = pass.color.as_slice() else {
        return Ok(false);
    };
    if pass.depth.is_some() {
        return Ok(false);
    }
    let desc = MTLRenderPassDescriptor::new();
    let texture = &color.texture.tex;
    desc.setRenderTargetWidth(texture.width());
    desc.setRenderTargetHeight(texture.height());
    // SAFETY: slot zero is within Metal's color attachment array.
    let attachment = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
    attachment.setTexture(Some(texture));
    attachment.setStoreAction(MTLStoreAction::Store);
    if let Some([red, green, blue, alpha]) = color.clear {
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setClearColor(MTLClearColor {
            red,
            green,
            blue,
            alpha,
        });
    } else {
        attachment.setLoadAction(MTLLoadAction::Load);
    }
    Ok(
        parallel_render::try_encode_children(cb, &desc, pass, proof, mode)?
            == parallel_render::ParallelEncode::Encoded,
    )
}

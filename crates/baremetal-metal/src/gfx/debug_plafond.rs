//! The GPU ceiling runs the normal shader encoders without submitting their buffer.
//! The submission queue still executes blits, including value writes, and owns all events.

use super::*;

// Drop the retained command buffer before draining the pool of its autoreleased encoders.
pub(super) type Shadow = (Retained<ProtocolObject<dyn MTLCommandBuffer>>, SubmitPool);

impl Metal {
    pub(super) fn plafond_shadow(&self, needed: bool) -> Result<Option<Shadow>, String> {
        if !needed {
            return Ok(None);
        }
        // The staging queue is synchronous. The shadow must not consume a slot on a title
        // queue whose pending buffers may already be waiting for this submission's signal.
        let queue = self
            .stage_queue
            .get_or_init(|| self.dev.newCommandQueue())
            .as_ref()
            .ok_or("no queue for GPU ceiling's uncommitted buffer")?;
        // The submission's outer pool lives across pieces. Drain this one before getting
        // the next buffer so autoreleased objects don't keep the shadow's slot occupied.
        let pool = SubmitPool::push();
        let cb = queue
            .commandBuffer()
            .ok_or("no command buffer for GPU ceiling")?;
        if let Some(set) = self.pool_set.borrow().as_ref() {
            cb.useResidencySet(set);
        }
        Ok(Some((cb, pool)))
    }
}

pub(super) fn has_render_clear(rp: &RenderPass<'_, Metal>) -> bool {
    rp.color.iter().any(|target| target.clear.is_some())
        || rp
            .depth
            .as_ref()
            .is_some_and(|target| target.clear.is_some() || target.clear_stencil.is_some())
}

pub(super) fn skip_upscale(pass: &UpscalePass<Rc<Texture>>) {
    // shortcut: skip MetalFX for Dispatch and GPU rather than advancing its temporal history or
    // letting it retain a buffer that will never run; revisit if it supports throwaway encoding.
    if pass.replace {
        metalfx_upscale::stop();
        if pass.left_out {
            metalfx_upscale::missed();
        }
    }
}

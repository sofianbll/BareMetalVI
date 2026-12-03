//! Check the owned recipe of a direct texture-copy submission without encoding it.

use super::{Texture, TextureObject, direct_copy, mtl_texture_slices};
use crate::metal::{Fence, Metal};
use crate::resources::{BlitOp, Pass, PassSubmission};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLResource, MTLSharedEvent, MTLStorageMode, MTLTexture};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CopyCheck {
    Ineligible,
    Match,
    Difference,
}

pub(super) fn check_copies(work: &PassSubmission<'_, Metal>) -> CopyCheck {
    match OwnedCopyPacket::capture(work) {
        Some(packet) => packet.compare(work),
        None => CopyCheck::Ineligible,
    }
}

// Keep the initial event as a stable identity, not as the fence's current GPU epoch.
type FencePoint = (Retained<ProtocolObject<dyn MTLSharedEvent>>, u64);

struct OwnedCopyPacket {
    waits: Vec<FencePoint>,
    copies: Vec<TextureCopy>,
    signals: Vec<FencePoint>,
}

impl OwnedCopyPacket {
    fn capture(work: &PassSubmission<'_, Metal>) -> Option<Self> {
        let [Pass::Blit(ops)] = work.passes else {
            return None;
        };
        if ops.is_empty() {
            return None;
        }
        let copies = ops
            .iter()
            .map(TextureCopy::capture)
            .collect::<Option<_>>()?;
        let points =
            |fences: &[(&Fence, u64)]| fences.iter().map(|(f, v)| (f.0.clone(), *v)).collect();
        Some(Self {
            waits: points(work.waits),
            copies,
            signals: points(work.signals),
        })
    }

    fn compare(&self, work: &PassSubmission<'_, Metal>) -> CopyCheck {
        // Read the ordered submission directly; recapturing would repeat any capture mistake.
        let same_points = |captured: &[FencePoint], ordered: &[(&Fence, u64)]| {
            captured.len() == ordered.len()
                && captured
                    .iter()
                    .zip(ordered)
                    .all(|((event, value), (fence, target))| {
                        Retained::as_ptr(event) == Retained::as_ptr(&fence.0) && value == target
                    })
        };
        let [Pass::Blit(ops)] = work.passes else {
            return CopyCheck::Difference;
        };
        if same_points(&self.waits, work.waits)
            && self.copies.len() == ops.len()
            && self
                .copies
                .iter()
                .zip(ops)
                .all(|(copy, op)| copy.matches(op))
            && same_points(&self.signals, work.signals)
        {
            CopyCheck::Match
        } else {
            CopyCheck::Difference
        }
    }
}

struct TextureCopy {
    src: CopyEnd,
    dst: CopyEnd,
    size: [usize; 3],
}

impl TextureCopy {
    fn capture(op: &BlitOp<'_, Metal>) -> Option<Self> {
        let BlitOp::CopyTexture {
            src,
            src_mip,
            src_slice,
            src_origin,
            size,
            dst,
            dst_mip,
            dst_slice,
            dst_origin,
        } = *op
        else {
            return None;
        };
        // The ordered encoder must need neither a scratch transfer nor a format-changing view.
        if size.contains(&0)
            || !direct_copy(src.format, dst.format)
            || src.tex.pixelFormat() != dst.tex.pixelFormat()
        {
            return None;
        }
        Some(Self {
            src: CopyEnd::capture(src, src_mip, src_slice, src_origin, size)?,
            dst: CopyEnd::capture(dst, dst_mip, dst_slice, dst_origin, size)?,
            size,
        })
    }

    fn matches(&self, op: &BlitOp<'_, Metal>) -> bool {
        let BlitOp::CopyTexture {
            src,
            src_mip,
            src_slice,
            src_origin,
            size,
            dst,
            dst_mip,
            dst_slice,
            dst_origin,
        } = *op
        else {
            return false;
        };
        self.src.matches(src, src_mip, src_slice, src_origin)
            && self.size == size
            && self.dst.matches(dst, dst_mip, dst_slice, dst_origin)
    }
}

struct CopyEnd {
    texture: TextureObject,
    mip: usize,
    slice: usize,
    origin: [usize; 3],
}

impl CopyEnd {
    fn capture(
        texture: &Texture,
        mip: usize,
        slice: usize,
        origin: [usize; 3],
        size: [usize; 3],
    ) -> Option<Self> {
        let tex = &*texture.tex;
        if mip >= tex.mipmapLevelCount() || slice >= mtl_texture_slices(tex) {
            return None;
        }
        let dims = [tex.width(), tex.height(), tex.depth()];
        if (0..3).any(|axis| origin[axis].saturating_add(size[axis]) > (dims[axis] >> mip).max(1))
            || !metal_owned(tex)
        {
            return None;
        }
        Some(Self {
            texture: texture.tex.clone(),
            mip,
            slice,
            origin,
        })
    }

    fn matches(&self, texture: &Texture, mip: usize, slice: usize, origin: [usize; 3]) -> bool {
        Retained::as_ptr(&self.texture) == Retained::as_ptr(&texture.tex)
            && self.mip == mip
            && self.slice == slice
            && self.origin == origin
    }
}

fn metal_owned(tex: &ProtocolObject<dyn MTLTexture>) -> bool {
    // A view retains its parent, but a buffer-backed parent can still point into guest memory.
    let owned = |tex: &ProtocolObject<dyn MTLTexture>| {
        tex.buffer().is_none() && tex.storageMode() != MTLStorageMode::Memoryless
    };
    owned(tex)
        && std::iter::successors(tex.parentTexture(), |parent| parent.parentTexture())
            .all(|parent| owned(&parent))
}

#[cfg(test)]
mod tests;

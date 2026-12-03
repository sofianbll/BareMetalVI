use super::{CopyCheck, OwnedCopyPacket, check_copies};
use crate::backend::ComputeBackend;
use crate::gfx::Texture;
use crate::metal::Metal;
use crate::resources::{
    BlitOp, Format, Pass, PassSubmission, ResourceBackend, TexDim, TextureDesc,
};

fn copy<'a>(src: &'a Texture, dst: &'a Texture) -> BlitOp<'a, Metal> {
    BlitOp::CopyTexture {
        src,
        src_mip: 0,
        src_slice: 0,
        src_origin: [1, 2, 0],
        size: [3, 4, 1],
        dst,
        dst_mip: 0,
        dst_slice: 0,
        dst_origin: [2, 1, 0],
    }
}

#[test]
fn check_copies_detects_changes_in_the_owned_recipe() {
    let metal = Metal::new().unwrap();
    let desc = TextureDesc {
        dim: TexDim::D2Array,
        depth_or_layers: 2,
        mips: 3,
        ..TextureDesc::d2(Format::Rgba8Unorm, 16, 16)
    };
    let src = metal.create_texture(&desc).unwrap();
    let dst = metal.create_texture(&desc).unwrap();
    let wait = metal.create_fence(3).unwrap();
    let signal = metal.create_fence(0).unwrap();
    let passes = [Pass::Blit(vec![
        copy(&src, &dst),
        BlitOp::CopyTexture {
            src: &dst,
            src_mip: 1,
            src_slice: 1,
            src_origin: [2, 0, 0],
            size: [2, 3, 1],
            dst: &src,
            dst_mip: 2,
            dst_slice: 0,
            dst_origin: [1, 1, 0],
        },
    ])];
    let work = PassSubmission {
        passes: &passes,
        waits: &[(&wait, 3), (&signal, 0)],
        signals: &[(&signal, 9)],
    };
    assert_eq!(check_copies(&work), CopyCheck::Match);
    assert_eq!(metal.command_buffers(), 0);

    let mut packet = OwnedCopyPacket::capture(&work).expect("a direct copy packet");
    packet.copies.swap(0, 1);
    assert_eq!(
        packet.compare(&work),
        CopyCheck::Difference,
        "copy order matters"
    );
    packet.copies.swap(0, 1);
    packet.copies[0].src.mip = 1;
    assert_eq!(
        packet.compare(&work),
        CopyCheck::Difference,
        "a different in-bounds mip matters"
    );
    packet.copies[0].src.mip = 0;
    assert_eq!(packet.compare(&work), CopyCheck::Match);

    for changed in [
        PassSubmission {
            waits: &[(&signal, 0), (&wait, 3)],
            ..work
        },
        PassSubmission {
            signals: &[(&wait, 9)],
            ..work
        },
        PassSubmission {
            signals: &[(&signal, 8)],
            ..work
        },
    ] {
        assert_eq!(packet.compare(&changed), CopyCheck::Difference);
    }
}

#[test]
fn check_copies_rejects_the_whole_packet_if_any_work_is_outside_coverage() {
    let metal = Metal::new().unwrap();
    let desc = TextureDesc::d2(Format::Rgba8Unorm, 8, 8);
    let src = metal.create_texture(&desc).unwrap();
    let dst = metal.create_texture(&desc).unwrap();
    let cast = metal
        .create_texture(&TextureDesc {
            format: Format::Rgba8Uint,
            ..desc
        })
        .unwrap();
    let pitch = metal.linear_alignment(desc.format).max(256);
    let (buffer, address) = metal.host_buffer(pitch * desc.height).unwrap();
    let backed = metal
        .create_texture_over_memory(&buffer, address, &desc, pitch)
        .unwrap();
    let mut oversized = copy(&src, &dst);
    if let BlitOp::CopyTexture { size, .. } = &mut oversized {
        *size = [usize::MAX, 1, 1];
    }

    let reject = |passes: &[Pass<'_, Metal>]| {
        assert_eq!(
            check_copies(&PassSubmission {
                passes,
                waits: &[],
                signals: &[],
            }),
            CopyCheck::Ineligible
        );
    };
    reject(&[]);
    reject(&[Pass::Blit(vec![])]);
    reject(&[
        Pass::Blit(vec![copy(&src, &dst)]),
        Pass::Blit(vec![copy(&dst, &src)]),
    ]);
    for outside in [
        BlitOp::Fill {
            dst: (&buffer, address),
            len: 8,
            value: 1,
        },
        copy(&backed, &dst),
        copy(&src, &cast),
        oversized,
    ] {
        reject(&[Pass::Blit(vec![copy(&src, &dst), outside])]);
    }
}

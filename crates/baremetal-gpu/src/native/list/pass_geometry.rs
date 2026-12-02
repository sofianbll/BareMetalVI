//! Geometry of recorded commands in the existing pass-trace window.

use super::{Cmd, DrawState, GraphicsBackend, NativeList};
use std::fmt::Display;

pub(super) fn csv<T: Display, const N: usize>(values: [T; N]) -> String {
    values.map(|n| n.to_string()).join(",")
}

fn bounds([x, y, z]: [usize; 3], [w, h, d]: [usize; 3]) -> String {
    csv([
        x,
        y,
        z,
        x.saturating_add(w),
        y.saturating_add(h),
        z.saturating_add(d),
    ])
}

pub(super) fn draw(state: DrawState, colors: usize, depth: bool) -> String {
    let viewport = state.viewport.map_or_else(
        || "default".to_owned(),
        |v| csv([v.x, v.y, v.width, v.height]),
    );
    let scissor = state.scissor.map_or_else(|| "default".to_owned(), csv);
    let extent = if colors == 0 && !depth {
        "targetless-pass-extent"
    } else {
        "target-intersection"
    };
    let viewport_applied = match state.viewport {
        Some(v) if v.width <= 0.0 || v.height <= 0.0 => "skip",
        Some(_) => &viewport,
        None => extent,
    };
    let clamp = if state.scissor.is_some() {
        "clamp-to-"
    } else {
        ""
    };
    format!(
        "kind=draw-geometry stage=recorded viewport={viewport} scissor={scissor} \
         viewport_if_encoded={viewport_applied} scissor_if_encoded={clamp}{extent} \
         color_attachments={colors} depth_attachment={depth}"
    )
}

impl<B: GraphicsBackend> NativeList<B> {
    /// One title copy can record several commands (one per mip and slice).
    pub(crate) fn pass_copy_geometry(
        &mut self,
        start: usize,
        description: &str,
        same_block_extent: bool,
        footprint_origin: [usize; 3],
    ) {
        let end = self.cmds.len();
        let Some(commands) = self.cmds.get(start..end) else {
            return;
        };
        for (i, command) in commands.iter().enumerate() {
            let (src_box, dst_box, levels) = match command {
                Cmd::CopyTexture {
                    src_mip,
                    src_slice,
                    src_origin,
                    size,
                    dst_mip,
                    dst_slice,
                    dst_origin,
                    ..
                } => (
                    bounds(*src_origin, *size),
                    if same_block_extent {
                        bounds(*dst_origin, *size)
                    } else {
                        "unknown".to_owned()
                    },
                    format!("src_level={src_mip},{src_slice} dst_level={dst_mip},{dst_slice}"),
                ),
                Cmd::CopyBufferToTexture {
                    size,
                    dst_mip,
                    dst_slice,
                    dst_origin,
                    ..
                } => (
                    bounds(footprint_origin, *size),
                    bounds(*dst_origin, *size),
                    format!("src_level=footprint dst_level={dst_mip},{dst_slice}"),
                ),
                Cmd::CopyTextureToBuffer {
                    src_mip,
                    src_slice,
                    src_origin,
                    size,
                    ..
                } => (
                    bounds(*src_origin, *size),
                    bounds(footprint_origin, *size),
                    format!("src_level={src_mip},{src_slice} dst_level=footprint"),
                ),
                _ => continue,
            };
            self.notes.push((
                start + i,
                format!(
                    "kind=copy-geometry stage=recorded op_ci={end} {description} {levels} \
                     src_box={src_box} dst_box={dst_box} scaled=false"
                ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use baremetal_backend::resources::Viewport;

    #[test]
    fn draw_reports_requested_geometry_without_claiming_encoding() {
        let geometry = draw(
            DrawState {
                viewport: Some(Viewport {
                    x: 2.5,
                    y: -3.0,
                    width: 3840.0,
                    height: 2160.0,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }),
                scissor: Some([-5, 6, 3840, 2160]),
                ..Default::default()
            },
            1,
            true,
        );
        assert_eq!(
            geometry,
            "kind=draw-geometry stage=recorded viewport=2.5,-3,3840,2160 scissor=-5,6,3840,2160 viewport_if_encoded=2.5,-3,3840,2160 scissor_if_encoded=clamp-to-target-intersection color_attachments=1 depth_attachment=true"
        );
        assert!(draw(DrawState::default(), 0, false).contains(
            "viewport=default scissor=default viewport_if_encoded=targetless-pass-extent"
        ));
    }

    #[test]
    fn copy_bounds_keep_offset_and_extent_separate() {
        assert_eq!(bounds([10, 20, 1], [30, 40, 2]), "10,20,1,40,60,3");
    }
}

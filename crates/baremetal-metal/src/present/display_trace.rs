//! Geometry of the last submitted presentation pass, independent of buffer identity.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct DrawableGeometry {
    pub(super) requested: [u64; 2],
    pub(super) size: [usize; 2],
    pub(super) format: usize,
    pub(super) hdr: bool,
}

#[derive(Default)]
pub(super) struct PassTrace {
    last_drawable: Option<DrawableGeometry>,
    pub(super) planes: Vec<[usize; 3]>,
    pub(super) pending_planes: Vec<[usize; 3]>,
}

impl PassTrace {
    pub(super) fn submitted(&mut self, drawable: DrawableGeometry) -> bool {
        let changed = self.last_drawable != Some(drawable) || self.planes != self.pending_planes;
        if changed {
            self.last_drawable = Some(drawable);
            std::mem::swap(&mut self.planes, &mut self.pending_planes);
        }
        self.pending_planes.clear();
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_first_pass_and_changes_in_request_drawable_and_ordered_planes() {
        let mut trace = PassTrace::default();
        let mut drawable = DrawableGeometry {
            requested: [1920.0f64.to_bits(), 1080.0f64.to_bits()],
            size: [1920, 1080],
            format: 80,
            hdr: false,
        };
        let planes = [[1280, 720, 70], [3840, 2160, 70]];
        let mut observe = |drawable, planes: &[[usize; 3]]| {
            trace.pending_planes.extend_from_slice(planes);
            trace.submitted(drawable)
        };
        assert!(observe(drawable, &planes));
        assert!(!observe(drawable, &planes));
        drawable.requested[0] = 2560.0f64.to_bits();
        assert!(observe(drawable, &planes));
        drawable.size = [2560, 1440];
        assert!(observe(drawable, &planes));
        assert!(!observe(drawable, &planes));
        let reversed = [planes[1], planes[0]];
        assert!(observe(drawable, &reversed));
        assert!(!observe(drawable, &reversed));
        assert!(observe(drawable, &planes[..1]));
        assert!(observe(drawable, &planes));
    }

    #[test]
    fn logs_format_and_hdr_changes_at_constant_size() {
        let mut trace = PassTrace::default();
        let mut drawable = DrawableGeometry {
            requested: [640.0f64.to_bits(), 480.0f64.to_bits()],
            size: [640, 480],
            format: 80,
            hdr: false,
        };
        let mut observe = |drawable, format| {
            trace.pending_planes.push([640, 480, format]);
            trace.submitted(drawable)
        };
        assert!(observe(drawable, 70));
        assert!(observe(drawable, 90));
        assert!(!observe(drawable, 90));
        drawable.format = 94;
        assert!(observe(drawable, 90));
        drawable.hdr = true;
        assert!(observe(drawable, 90));
        assert!(!observe(drawable, 90));
    }
}

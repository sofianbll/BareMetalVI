//! Switch Pro-style pads that GameController does not list, read as raw HID.
//!
//! A licensed pad often reports no vendor or product id, so macOS keeps it out of
//! `GCController.controllers` (`GameControllerSupportedHIDDevice = No`) although it sends the
//! same full input reports as Nintendo's Pro Controller (report 0x30). `switch_pad.m` hands the
//! latest report over and `decode` turns it into the snapshot a `GCExtendedGamepad` gives, in
//! the Xbox layout. Nintendo's own Pro Controller is listed by GameController and keeps its path.
//! The triggers ZL and ZR are buttons on these pads: they read 0 or 1.

use baremetal_hle::modules::gameinput::ControllerSnapshot;

unsafe extern "C" {
    fn bm_switch_pad_report(out: *mut u8, capacity: usize) -> usize;
}

/// Where the face buttons land (`BAREMETAL_PAD_NINTENDO_LAYOUT`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// The bottom button is Xbox A, right B, left X, top Y: the game's prompts match the thumbs.
    Position,
    /// Nintendo's own letters: A, B, X, Y keep their names, so A and B (X and Y) swap places.
    Label,
}

impl Layout {
    /// The layout a setting asks for, and whether the value was understood: `position` (also the
    /// default for unset or empty) and `label`, in any case; anything else falls back to position.
    pub fn parse(raw: Option<&str>) -> (Self, bool) {
        match raw.map(str::trim).filter(|v| !v.is_empty()) {
            None => (Self::Position, true),
            Some(v) if v.eq_ignore_ascii_case("position") => (Self::Position, true),
            Some(v) if v.eq_ignore_ascii_case("label") => (Self::Label, true),
            Some(_) => (Self::Position, false),
        }
    }

    fn from_switch() -> Self {
        let raw = baremetal_core::switches::PAD_NINTENDO_LAYOUT.var().ok();
        let (layout, known) = Self::parse(raw.as_deref());
        if !known {
            tracing::warn!("BAREMETAL_PAD_NINTENDO_LAYOUT wants position or label");
        }
        layout
    }
}

/// An analog stick this close to the centre reads centred. Pads rest a few per cent off it and
/// their calibration lives in flash that is not read here. shortcut: one fixed radius and range
/// for every pad, upgrade by reading the pad's own calibration.
const STICK_DEAD: f32 = 0.15;
const STICK_CENTRE: f32 = 2048.0;
const STICK_RANGE: f32 = 1500.0;

/// One stick from its two 12-bit samples to -1..1 (up positive), dead zone spread over the rest.
fn stick(x: u16, y: u16) -> (f32, f32) {
    let x = ((f32::from(x) - STICK_CENTRE) / STICK_RANGE).clamp(-1.0, 1.0);
    let y = ((f32::from(y) - STICK_CENTRE) / STICK_RANGE).clamp(-1.0, 1.0);
    let length = x.hypot(y);
    if length <= STICK_DEAD {
        return (0.0, 0.0);
    }
    let scale = ((length - STICK_DEAD) / (1.0 - STICK_DEAD)).min(1.0) / length;
    (x * scale, y * scale)
}

/// A full input report (id 0x30, 49 bytes with the id): bytes 3 to 5 are the buttons, 6 to 8 the
/// left stick and 9 to 11 the right, two 12-bit samples packed in three bytes.
pub fn decode(report: &[u8], layout: Layout) -> Option<ControllerSnapshot> {
    if report.len() < 12 || report[0] != 0x30 {
        return None;
    }
    let (right, shared, left) = (report[3], report[4], report[5]);
    let bit = |byte: u8, mask: u8| byte & mask != 0;
    let (bottom, east, west, top) = (
        bit(right, 0x04),
        bit(right, 0x08),
        bit(right, 0x01),
        bit(right, 0x02),
    );
    // Nintendo prints B at the bottom, A right, Y left and X at the top.
    let (a, b, x, y) = match layout {
        Layout::Position => (bottom, east, west, top),
        Layout::Label => (east, bottom, top, west),
    };
    let sample = |lo: u8, mid: u8, hi: u8| {
        (
            u16::from(lo) | (u16::from(mid & 0x0f) << 8),
            u16::from(mid >> 4) | (u16::from(hi) << 4),
        )
    };
    let (lx, ly) = sample(report[6], report[7], report[8]);
    let (rx, ry) = sample(report[9], report[10], report[11]);
    let (left_x, left_y) = stick(lx, ly);
    let (right_x, right_y) = stick(rx, ry);
    Some(ControllerSnapshot {
        a,
        b,
        x,
        y,
        up: bit(left, 0x02),
        down: bit(left, 0x01),
        left: bit(left, 0x08),
        right: bit(left, 0x04),
        left_shoulder: bit(left, 0x40),
        right_shoulder: bit(right, 0x40),
        left_stick: bit(shared, 0x08),
        right_stick: bit(shared, 0x04),
        menu: bit(shared, 0x02),
        view: bit(shared, 0x01),
        left_trigger: if bit(left, 0x80) { 1.0 } else { 0.0 },
        right_trigger: if bit(right, 0x80) { 1.0 } else { 0.0 },
        left_x,
        left_y,
        right_x,
        right_y,
        ..Default::default()
    })
}

/// The latest reading of a Switch-style pad GameController does not list, `None` when there is none.
/// Main thread only: the reports arrive on its run loop.
pub fn poll() -> Option<ControllerSnapshot> {
    static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();
    let mut report = [0u8; 64];
    // SAFETY: `report` has the capacity passed; the function copies at most that many bytes.
    let size = unsafe { bm_switch_pad_report(report.as_mut_ptr(), report.len()) };
    decode(&report[..size], *LAYOUT.get_or_init(Layout::from_switch))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report with the three button bytes and both sticks at rest.
    fn report(right: u8, shared: u8, left: u8) -> [u8; 49] {
        let mut r = [0u8; 49];
        r[0] = 0x30;
        (r[3], r[4], r[5]) = (right, shared, left);
        // 2048 = 0x800 for x and for y: x is 0x00 and the low nibble 8, y the high nibble 0 and 0x80.
        r[6..12].copy_from_slice(&[0x00, 0x08, 0x80, 0x00, 0x08, 0x80]);
        r
    }

    #[test]
    fn face_buttons_follow_their_position_by_default() {
        // Nintendo B (bottom), A (right), Y (left), X (top).
        for (byte, expect) in [
            (0x04, (true, false, false, false)),
            (0x08, (false, true, false, false)),
            (0x01, (false, false, true, false)),
            (0x02, (false, false, false, true)),
        ] {
            let s = decode(&report(byte, 0, 0), Layout::Position).unwrap();
            assert_eq!((s.a, s.b, s.x, s.y), expect, "right byte {byte:#04x}");
        }
    }

    #[test]
    fn face_buttons_follow_their_label_on_request() {
        for (byte, expect) in [
            (0x08, (true, false, false, false)),
            (0x04, (false, true, false, false)),
            (0x02, (false, false, true, false)),
            (0x01, (false, false, false, true)),
        ] {
            let s = decode(&report(byte, 0, 0), Layout::Label).unwrap();
            assert_eq!((s.a, s.b, s.x, s.y), expect, "right byte {byte:#04x}");
        }
    }

    #[test]
    fn other_buttons_do_not_depend_on_the_layout() {
        for layout in [Layout::Position, Layout::Label] {
            let s = decode(
                &report(
                    0x40 | 0x80,
                    0x01 | 0x02 | 0x04 | 0x08,
                    0x40 | 0x80 | 0x02 | 0x04,
                ),
                layout,
            )
            .unwrap();
            assert!(s.right_shoulder && s.left_shoulder && s.view && s.menu);
            assert!(s.right_stick && s.left_stick && s.up && s.right && !s.down && !s.left);
            assert_eq!((s.left_trigger, s.right_trigger), (1.0, 1.0));
            assert!(!s.a && !s.b && !s.x && !s.y);
        }
        let s = decode(&report(0, 0, 0x01 | 0x08), Layout::Position).unwrap();
        assert!(s.down && s.left && !s.up && !s.right);
        assert_eq!((s.left_trigger, s.right_trigger), (0.0, 0.0));
    }

    #[test]
    fn resting_sticks_read_centred() {
        assert_eq!(
            decode(&report(0, 0, 0), Layout::Position),
            Some(ControllerSnapshot::default())
        );
        // A pad that rests 90 and 160 off the centre, as the licensed one does.
        let mut r = report(0, 0, 0);
        r[6..9].copy_from_slice(&[0xa9, 0xc7, 0x89]); // x 0x7a9, y 0x89c
        let s = decode(&r, Layout::Position).unwrap();
        assert_eq!((s.left_x, s.left_y), (0.0, 0.0));
    }

    #[test]
    fn stick_travel_reaches_both_ends_and_up_is_positive() {
        let mut r = report(0, 0, 0);
        r[6..9].copy_from_slice(&[0xff, 0xff, 0xff]); // x 4095, y 4095: top right
        r[9..12].copy_from_slice(&[0x00, 0x00, 0x00]); // x 0, y 0: bottom left
        let s = decode(&r, Layout::Position).unwrap();
        assert!(s.left_x > 0.0 && s.left_y > 0.0 && s.right_x < 0.0 && s.right_y < 0.0);
        assert!(s.left_x.hypot(s.left_y) <= 1.0001 && s.right_x.hypot(s.right_y) <= 1.0001);
        // Straight right, 1000 over the centre: past the dead zone, below full travel.
        r[6..9].copy_from_slice(&[0xe8, 0x0b, 0x80]); // x 0xbe8 = 3048, y 0x800
        let s = decode(&r, Layout::Position).unwrap();
        assert!((s.left_x - (1000.0 / 1500.0 - 0.15) / 0.85).abs() < 1e-4 && s.left_y == 0.0);
    }

    #[test]
    fn other_reports_are_not_ours() {
        let mut r = report(0x04, 0, 0);
        r[0] = 0x3f;
        assert_eq!(decode(&r, Layout::Position), None);
        assert_eq!(decode(&r[..8], Layout::Position), None);
        assert_eq!(decode(&[], Layout::Position), None);
    }

    #[test]
    fn layout_setting_values() {
        assert_eq!(Layout::parse(None), (Layout::Position, true));
        assert_eq!(Layout::parse(Some(" Label ")), (Layout::Label, true));
        assert_eq!(Layout::parse(Some("position")), (Layout::Position, true));
        assert_eq!(Layout::parse(Some("")), (Layout::Position, true));
        assert_eq!(Layout::parse(Some("abxy")), (Layout::Position, false));
    }
}

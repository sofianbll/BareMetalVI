//! Destructive-to-picture diagnostics. The selected interventions arm together.

use super::{
    DEBUG_PLAFOND_DEPART_IMAGE, DEBUG_PLAFOND_DISPATCH, DEBUG_PLAFOND_ENCODAGE, DEBUG_PLAFOND_GPU,
    DEBUG_PLAFOND_MIROIR, DEBUG_PLAFOND_TEXTURES, Switch, ValueEvidence,
};
use std::fmt;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Miroir,
    Encodage,
    Dispatch,
    Gpu,
    Textures,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Modes(u8);

impl Modes {
    pub fn contains(self, mode: Mode) -> bool {
        self.0 & (1 << mode as u8) != 0
    }

    fn selected(self) -> Option<Self> {
        (self.0 != 0).then_some(self)
    }
}

impl From<Mode> for Modes {
    fn from(mode: Mode) -> Self {
        Self(1 << mode as u8)
    }
}

impl FromIterator<Mode> for Modes {
    fn from_iter<T: IntoIterator<Item = Mode>>(modes: T) -> Self {
        modes.into_iter().fold(Self::default(), |selected, mode| {
            Self(selected.0 | Self::from(mode).0)
        })
    }
}

impl fmt::Debug for Modes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(
                MODES
                    .into_iter()
                    .map(|(mode, _)| mode)
                    .filter(|&mode| self.contains(mode)),
            )
            .finish()
    }
}

const MODES: [(Mode, Switch); 5] = [
    (Mode::Miroir, DEBUG_PLAFOND_MIROIR),
    (Mode::Encodage, DEBUG_PLAFOND_ENCODAGE),
    (Mode::Dispatch, DEBUG_PLAFOND_DISPATCH),
    (Mode::Gpu, DEBUG_PLAFOND_GPU),
    (Mode::Textures, DEBUG_PLAFOND_TEXTURES),
];

const DEFAULT_START: u64 = 1800;
static PROGRESS: Progress = Progress {
    armed: AtomicBool::new(false),
    presented: AtomicU64::new(0),
};

#[derive(Default)]
struct Progress {
    armed: AtomicBool,
    presented: AtomicU64,
}

impl Progress {
    fn arm(&self, mode: Option<Modes>, frame: u64, start: u64) -> Option<Modes> {
        mode.filter(|_| frame >= start && !self.armed.swap(true, Ordering::AcqRel))
    }

    fn record(&self, mode: Option<Modes>) -> Option<(Modes, u64)> {
        let mode = mode?;
        self.armed
            .load(Ordering::Acquire)
            .then(|| (mode, self.presented.fetch_add(1, Ordering::Relaxed) + 1))
    }
}

fn select(enabled: [bool; MODES.len()]) -> Modes {
    MODES
        .into_iter()
        .zip(enabled)
        .filter_map(|((mode, _), on)| on.then_some(mode))
        .collect()
}

fn start_at(raw: Option<&str>) -> (u64, ValueEvidence) {
    match raw {
        None => (
            DEFAULT_START,
            ValueEvidence::Default(DEFAULT_START.to_string()),
        ),
        Some(raw) => match raw.parse::<u64>() {
            Ok(frame) => (frame, ValueEvidence::Accepted(frame.to_string())),
            Err(_) => (
                DEFAULT_START,
                ValueEvidence::Fallback(DEFAULT_START.to_string()),
            ),
        },
    }
}

fn config() -> (Modes, u64) {
    static CONFIG: OnceLock<(Modes, u64)> = OnceLock::new();
    *CONFIG.get_or_init(|| {
        let mode = select(MODES.map(|(_, switch)| switch.on()));
        (mode, DEBUG_PLAFOND_DEPART_IMAGE.read_value(start_at))
    })
}

pub fn requested() -> Option<Modes> {
    config().0.selected()
}

pub fn active() -> Modes {
    let (mode, start) = config();
    if start == 0 || PROGRESS.armed.load(Ordering::Acquire) {
        mode
    } else {
        Modes::default()
    }
}

/// Return the set once, when Present first reaches the starting frame.
pub fn observe_present(frame: u64) -> Option<Modes> {
    let (mode, start) = config();
    PROGRESS.arm(mode.selected(), frame, start)
}

/// Count only a presentation accepted by the backend, including headless presentations.
pub fn record_presented() -> Option<(Modes, u64)> {
    PROGRESS.record(requested())
}

/// Lock-free: the host reads this during submission while it owns the title mutex.
pub fn presented_since_arming() -> u64 {
    PROGRESS.presented.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ceiling_is_off_by_default_and_independent() {
        assert_eq!(
            select(MODES.map(|(_, switch)| switch.on_for(None))).selected(),
            None
        );
        for mask in 0..(1 << MODES.len()) {
            let enabled = std::array::from_fn(|i| mask & (1 << i) != 0);
            let selected = select(enabled);
            assert_eq!(selected.selected().is_some(), mask != 0);
            for ((mode, _), on) in MODES.into_iter().zip(enabled) {
                assert_eq!(selected.contains(mode), on, "{mode:?} in mask {mask}");
            }
        }
    }

    #[test]
    fn ceilings_keep_warmup_unless_explicitly_started_at_zero() {
        assert_eq!(start_at(None).0, 1800);
        assert_eq!(start_at(Some("0")).0, 0);
        assert_eq!(start_at(Some("invalid")).0, 1800);
    }

    #[test]
    fn only_a_selected_and_armed_ceiling_counts_presentations() {
        let all = select([true; MODES.len()]);
        for mode in MODES
            .map(|(mode, _)| Modes::from(mode))
            .into_iter()
            .chain([all])
        {
            let progress = Progress::default();
            assert_eq!(progress.record(Some(mode)), None);
            assert_eq!(progress.arm(Some(mode), 7, 8), None);
            assert_eq!(progress.arm(Some(mode), 8, 8), Some(mode));
            assert_eq!(progress.arm(Some(mode), 9, 8), None);
            assert_eq!(progress.record(None), None);
            assert_eq!(progress.record(Some(mode)), Some((mode, 1)));
            assert_eq!(progress.record(Some(mode)), Some((mode, 2)));
        }
    }
}

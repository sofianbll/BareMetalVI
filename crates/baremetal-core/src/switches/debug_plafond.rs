//! Destructive-to-picture diagnostics, one independent intervention per run.

use super::{
    DEBUG_PLAFOND_DEPART_IMAGE, DEBUG_PLAFOND_DISPATCH, DEBUG_PLAFOND_ENCODAGE,
    DEBUG_PLAFOND_ENREGISTREMENT, DEBUG_PLAFOND_GPU, DEBUG_PLAFOND_MIROIR, DEBUG_PLAFOND_TEXTURES,
    Switch, ValueEvidence,
};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Miroir,
    Encodage,
    Dispatch,
    Gpu,
    Textures,
    Enregistrement,
}

const MODES: [(Mode, Switch); 6] = [
    (Mode::Miroir, DEBUG_PLAFOND_MIROIR),
    (Mode::Encodage, DEBUG_PLAFOND_ENCODAGE),
    (Mode::Dispatch, DEBUG_PLAFOND_DISPATCH),
    (Mode::Gpu, DEBUG_PLAFOND_GPU),
    (Mode::Textures, DEBUG_PLAFOND_TEXTURES),
    (Mode::Enregistrement, DEBUG_PLAFOND_ENREGISTREMENT),
];

const DEFAULT_START: u64 = 1800;
static ARMED: AtomicBool = AtomicBool::new(false);

fn select(enabled: [bool; MODES.len()]) -> Result<Option<Mode>, ()> {
    let mut selected = MODES
        .into_iter()
        .zip(enabled)
        .filter_map(|((mode, _), on)| on.then_some(mode));
    let first = selected.next();
    if selected.next().is_some() {
        Err(())
    } else {
        Ok(first)
    }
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

fn config() -> (Option<Mode>, u64) {
    static CONFIG: OnceLock<(Option<Mode>, u64)> = OnceLock::new();
    *CONFIG.get_or_init(|| {
        let mode = select(MODES.map(|(_, switch)| switch.on())).unwrap_or_else(|()| {
            eprintln!("baremetal: DEBUG_PLAFOND disabled: select exactly one ceiling diagnostic");
            None
        });
        (mode, DEBUG_PLAFOND_DEPART_IMAGE.read_value(start_at))
    })
}

pub fn requested() -> Option<Mode> {
    config().0
}

pub fn active() -> Option<Mode> {
    let (mode, start) = config();
    mode.filter(|_| start == 0 || ARMED.load(Ordering::Acquire))
}

/// Return the mode once, when Present first reaches the starting frame.
pub fn observe_present(frame: u64) -> Option<Mode> {
    let (mode, start) = config();
    mode.filter(|_| frame >= start && !ARMED.swap(true, Ordering::AcqRel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ceiling_is_off_by_default_and_independent() {
        assert_eq!(
            select(MODES.map(|(_, switch)| switch.on_for(None))),
            Ok(None)
        );
        for (index, (mode, _)) in MODES.into_iter().enumerate() {
            assert_eq!(select(std::array::from_fn(|i| i == index)), Ok(Some(mode)));
        }
        assert_eq!(select([true; 6]), Err(()));
    }

    #[test]
    fn ceilings_keep_warmup_unless_explicitly_started_at_zero() {
        assert_eq!(start_at(None).0, 1800);
        assert_eq!(start_at(Some("0")).0, 0);
        assert_eq!(start_at(Some("invalid")).0, 1800);
    }
}

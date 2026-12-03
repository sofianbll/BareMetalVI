//! Effective submission modes, read once before the title starts.

use super::{
    RENDER_PARALLEL, RENDER_PARALLEL_CHILDREN, RENDER_PARALLEL_DOMAINS,
    RENDER_PARALLEL_DYNAMIC_BATCH, RENDER_PARALLEL_DYNAMIC_BATCH_MIN,
    RENDER_PARALLEL_DYNAMIC_TABLES, RENDER_PARALLEL_INDIRECT_RUN, RENDER_PARALLEL_PREP,
    RENDER_PARALLEL_WORKER, ValueEvidence,
};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Mode {
    Off,
    Check,
    On,
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub worker: Mode,
    pub children: Mode,
    pub prep: Mode,
    pub domains: Mode,
    pub dynamic_tables: Mode,
    pub dynamic_batch: Mode,
    pub dynamic_batch_min: usize,
    pub indirect_run: Mode,
}

pub fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let master = RENDER_PARALLEL.read_value(|raw| parse(raw, Mode::On));
        let check_cap = master.min(Mode::Check);
        Config {
            worker: RENDER_PARALLEL_WORKER.read_value(|raw| parse(raw, check_cap)),
            children: RENDER_PARALLEL_CHILDREN.read_value(|raw| parse(raw, master)),
            prep: RENDER_PARALLEL_PREP.read_value(|raw| parse(raw, check_cap)),
            domains: RENDER_PARALLEL_DOMAINS.read_value(|raw| parse(raw, check_cap)),
            dynamic_tables: RENDER_PARALLEL_DYNAMIC_TABLES.read_value(|raw| parse(raw, master)),
            dynamic_batch: RENDER_PARALLEL_DYNAMIC_BATCH.read_value(|raw| parse(raw, master)),
            dynamic_batch_min: RENDER_PARALLEL_DYNAMIC_BATCH_MIN.read_value(parse_batch_min),
            indirect_run: RENDER_PARALLEL_INDIRECT_RUN.read_value(|raw| parse(raw, master)),
        }
    })
}

fn parse(raw: Option<&str>, cap: Mode) -> (Mode, ValueEvidence) {
    let requested = match raw {
        None => return (Mode::Off, ValueEvidence::Default("off".into())),
        Some("off" | "0") => Mode::Off,
        Some("check") => Mode::Check,
        Some("1") => Mode::On,
        Some(_) => return (Mode::Off, ValueEvidence::Fallback("off".into())),
    };
    let effective = requested.min(cap);
    let name = match effective {
        Mode::Off => "off",
        Mode::Check => "check",
        Mode::On => "1",
    };
    let evidence = if effective == requested {
        ValueEvidence::Accepted(name.into())
    } else {
        ValueEvidence::Fallback(name.into())
    };
    (effective, evidence)
}

fn parse_batch_min(raw: Option<&str>) -> (usize, ValueEvidence) {
    const DEFAULT: usize = 128;
    match raw {
        None => (DEFAULT, ValueEvidence::Default(DEFAULT.to_string())),
        Some(raw) => match raw.parse::<usize>() {
            Ok(value) if (16..=4096).contains(&value) => {
                (value, ValueEvidence::Accepted(value.to_string()))
            }
            _ => (DEFAULT, ValueEvidence::Fallback(DEFAULT.to_string())),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_and_invalid_modes_are_off() {
        assert_eq!(parse(None, Mode::On).0, Mode::Off);
        assert_eq!(parse(Some("enabled"), Mode::On).0, Mode::Off);
    }

    #[test]
    fn the_master_and_stage_caps_limit_effective_modes() {
        assert_eq!(parse(Some("1"), Mode::Off).0, Mode::Off);
        assert_eq!(parse(Some("1"), Mode::Check).0, Mode::Check);
        assert_eq!(parse(Some("check"), Mode::On).0, Mode::Check);
        assert_eq!(parse(Some("1"), Mode::On).0, Mode::On);
    }

    #[test]
    fn batch_size_uses_the_configured_bound_or_the_default() {
        assert_eq!(parse_batch_min(None).0, 128);
        assert_eq!(parse_batch_min(Some("16")).0, 16);
        assert_eq!(parse_batch_min(Some("4097")).0, 128);
    }
}

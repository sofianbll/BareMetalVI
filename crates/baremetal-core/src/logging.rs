//! One tracing setup for every binary.
//!
//! Filter with `BAREMETAL_LOG` (falls back to `RUST_LOG`), e.g.
//! `BAREMETAL_LOG=baremetal_loader=trace,info`. Debug and trace output exist
//! only in builds with the `diagnostics` feature; a plain release build
//! logs info and above whatever the filter asks for.

use crate::switches::{LOG, ValueEvidence};
use std::env::VarError;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// The most verbose level this build can log.
const CAP: LevelFilter = if cfg!(feature = "diagnostics") {
    LevelFilter::TRACE
} else {
    LevelFilter::INFO
};

pub fn init(default_level: &str) {
    let _ = init_with_evidence(default_level);
}

/// Initialize tracing as usual and return the actual filter selection without emitting evidence.
pub fn init_with_evidence(default_level: &str) -> ValueEvidence {
    let (filter, evidence) = select_filter(LOG.var(), || std::env::var("RUST_LOG"), default_level);
    let _ = tracing_subscriber::registry()
        .with(CAP)
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_writer(std::io::stderr),
        )
        .try_init();
    evidence
}

fn select_filter(
    baremetal: Result<String, VarError>,
    rust: impl FnOnce() -> Result<String, VarError>,
    default_level: &str,
) -> (EnvFilter, ValueEvidence) {
    let from_baremetal = baremetal.is_ok();
    if let Ok(value) = baremetal.or_else(|_| rust())
        && let Ok(filter) = EnvFilter::try_new(&value)
    {
        let level = observed_level(&value);
        let evidence = if from_baremetal {
            ValueEvidence::Accepted(level)
        } else {
            ValueEvidence::Fallback(level)
        };
        (filter, evidence)
    } else {
        (
            EnvFilter::new(default_level),
            ValueEvidence::Default(observed_level(default_level)),
        )
    }
}

fn observed_level(value: &str) -> String {
    match value {
        "off" | "error" | "warn" | "info" | "debug" | "trace" => value,
        _ => "redacted",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observation_preserves_filter_precedence() {
        let no_fallback = || -> Result<String, VarError> {
            panic!("RUST_LOG must not be read for a Unicode BAREMETAL_LOG value");
        };
        let (_, accepted) = select_filter(Ok("warn".into()), no_fallback, "info");
        let (_, rejected) = select_filter(Ok("[unclosed".into()), no_fallback, "info");
        let (_, fallback) = select_filter(Err(VarError::NotPresent), || Ok("error".into()), "info");
        let (_, redacted) = select_filter(Ok("baremetal_loader=trace".into()), no_fallback, "info");
        assert_eq!(accepted, ValueEvidence::Accepted("warn".into()));
        assert_eq!(rejected, ValueEvidence::Default("info".into()));
        assert_eq!(fallback, ValueEvidence::Fallback("error".into()));
        assert_eq!(redacted, ValueEvidence::Accepted("redacted".into()));
    }
}

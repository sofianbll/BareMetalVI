//! Evidence from the startup environment and the first registry accessor, not from downstream use.
//! `source=accepted`, `default` or `fallback` describe how `effective` was selected.
//! `via=raw` can replay a pure consumer parser; `via=typed` reports a decision the consumer made.

use super::{ALL, Kind, Rule, Switch, find};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::sync::atomic::{
    AtomicBool,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Once, OnceLock};

static PENDING: [AtomicBool; ALL.len()] = [const { AtomicBool::new(false) }; ALL.len()];
type Resolve = fn(&Switch, Option<&str>) -> Option<ValueEvidence>;
static RESOLVE: OnceLock<Resolve> = OnceLock::new();

/// A typed parser's decision. Text that may contain private data should be redacted by its owner.
#[derive(Debug, PartialEq, Eq)]
pub enum ValueEvidence {
    Accepted(String),
    Default(String),
    Fallback(String),
}

impl ValueEvidence {
    fn fields(&self) -> (&str, &str) {
        match self {
            Self::Accepted(value) => (value, "accepted"),
            Self::Default(value) => (value, "default"),
            Self::Fallback(value) => (value, "fallback"),
        }
    }
}

/// Log the supplied `BAREMETAL_*` names, then observe their first read via the registry.
/// Call once at startup, before the runtime starts reading switches. `resolve` may replay an
/// existing pure parser on the same input for settings whose semantics live outside the registry.
pub fn log_supplied(resolve: fn(&Switch, Option<&str>) -> Option<ValueEvidence>) {
    static START: Once = Once::new();
    START.call_once(|| {
        let _ = RESOLVE.set(resolve);
        inventory(
            std::env::vars_os(),
            &PENDING,
            &mut io::stderr().lock(),
            resolve,
        );
    });
}

fn inventory(
    env: impl IntoIterator<Item = (OsString, OsString)>,
    pending: &[AtomicBool],
    out: &mut impl Write,
    resolve: Resolve,
) {
    for (name, value) in env {
        if !name.as_encoded_bytes().starts_with(b"BAREMETAL_") {
            continue;
        }
        let switch = name.to_str().and_then(find);
        let resolved = switch.and_then(|s| resolve(s, value.to_str()));
        let (effective, source, input) = match (switch, &resolved) {
            (_, Some(evidence)) => {
                let (effective, source) = evidence.fields();
                (effective, Some(source), None)
            }
            (Some(s), None) if s.rule == Rule::Value => {
                ("unresolved", None, Some(value.as_os_str()))
            }
            (Some(s), None) => {
                let defaulted = s.rule == Rule::Number
                    && crate::switch::parse(Some(&value)) == crate::switch::Switch::Unknown;
                let source = if defaulted { "default" } else { "accepted" };
                (flag(s.on_for(Some(&value))), Some(source), None)
            }
            (None, None) => ("unknown", None, None),
        };
        write_record(out, &name, switch, effective, source, None, input);
        if let Some(s) = switch {
            pending[s.observation_slot].store(true, Release);
        }
    }
}

pub(super) enum Read<'a> {
    On(bool),
    IsSet(bool),
    Raw(Option<&'a OsStr>),
    Resolved(&'a ValueEvidence),
}

pub(super) fn read(switch: &Switch, read: Read<'_>) {
    if PENDING.get(switch.observation_slot).is_some_and(claim_read)
        && let Some(&resolve) = RESOLVE.get()
    {
        write_read(&mut io::stderr().lock(), switch, read, resolve);
    }
}

fn claim_read(pending: &AtomicBool) -> bool {
    pending.load(Relaxed) && pending.swap(false, Acquire)
}

#[cold]
fn write_read(out: &mut impl Write, switch: &Switch, read: Read<'_>, resolve: Resolve) {
    let resolved = match read {
        Read::Raw(raw) => resolve(switch, raw.and_then(OsStr::to_str)),
        _ => None,
    };
    let (effective, source, via, input) = match read {
        Read::On(set) if switch.rule == Rule::Value => (presence(set), None, "on", None),
        Read::On(on) => (flag(on), None, "on", None),
        Read::IsSet(set) if switch.rule == Rule::Set => (flag(set), None, "is_set", None),
        Read::IsSet(set) => (presence(set), None, "is_set", None),
        Read::Raw(raw) => match &resolved {
            Some(evidence) => {
                let (effective, source) = evidence.fields();
                (effective, Some(source), "raw", None)
            }
            None => (presence(raw.is_some()), None, "raw", raw),
        },
        Read::Resolved(evidence) => {
            let (effective, source) = evidence.fields();
            (effective, Some(source), "typed", None)
        }
    };
    write_record(
        out,
        OsStr::new(switch.name),
        Some(switch),
        effective,
        source,
        Some(via),
        input,
    );
}

fn flag(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

fn presence(set: bool) -> &'static str {
    if set { "unresolved" } else { "unavailable" }
}

fn write_record(
    out: &mut impl Write,
    name: &OsStr,
    switch: Option<&Switch>,
    effective: &str,
    source: Option<&str>,
    via: Option<&str>,
    input: Option<&OsStr>,
) {
    let mut line = String::from("observability: switch name=");
    if let Some(name) = name
        .to_str()
        .filter(|n| n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    {
        line.push_str(name);
    } else {
        let _ = write!(line, "{name:?}");
    }
    let _ = write!(
        line,
        " recognized={} effective={effective} read={}",
        switch.is_some(),
        via.is_some(),
    );
    if let Some(via) = via {
        let _ = write!(line, " via={via}");
    }
    if let Some(source) = source {
        let _ = write!(line, " source={source}");
    }
    // Unknown values and free text may carry private paths or other sensitive data.
    if switch.is_some_and(|s| !matches!(s.kind, Kind::String | Kind::List))
        && let Some(input) = input.and_then(OsStr::to_str).filter(|v| {
            v.len() <= 32
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" ._+-".contains(&b))
        })
    {
        let _ = write!(line, " input={input:?}");
    }
    let _ = writeln!(out, "{line}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::switches::{CACHE_DIR, MUTE, RENDER_SCALE};

    #[test]
    fn inventory_reports_registry_evidence_without_claiming_a_read() {
        let env = [
            ("OTHER", "ignored"),
            (MUTE.name, " 2 "),
            (RENDER_SCALE.name, "0.75"),
            (CACHE_DIR.name, "private/path"),
            ("BAREMETAL_TEST_UNRECOGNIZED", "do not log"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let pending = [const { AtomicBool::new(false) }; ALL.len()];
        let mut out = Vec::new();
        inventory(env, &pending, &mut out, |_, _| None);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "observability: switch name=BAREMETAL_MUTE recognized=true effective=true read=false source=accepted\n",
                "observability: switch name=BAREMETAL_RENDER_SCALE recognized=true effective=unresolved read=false input=\"0.75\"\n",
                "observability: switch name=BAREMETAL_CACHE_DIR recognized=true effective=unresolved read=false\n",
                "observability: switch name=BAREMETAL_TEST_UNRECOGNIZED recognized=false effective=unknown read=false\n",
            ),
        );
        assert!(claim_read(&pending[MUTE.observation_slot]));
        assert!(!claim_read(&pending[MUTE.observation_slot]));
        assert!(claim_read(&pending[RENDER_SCALE.observation_slot]));
        assert!(claim_read(&pending[CACHE_DIR.observation_slot]));
    }

    #[test]
    fn read_reports_accessor_result_without_claiming_downstream_use() {
        let mut out = Vec::new();
        write_read(&mut out, &MUTE, Read::IsSet(true), |_, _| None);
        write_read(&mut out, &MUTE, Read::On(false), |_, _| None);
        write_read(
            &mut out,
            &RENDER_SCALE,
            Read::Raw(Some(OsStr::new("0.75"))),
            |_, _| None,
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "observability: switch name=BAREMETAL_MUTE recognized=true effective=unresolved read=true via=is_set\n",
                "observability: switch name=BAREMETAL_MUTE recognized=true effective=false read=true via=on\n",
                "observability: switch name=BAREMETAL_RENDER_SCALE recognized=true effective=unresolved read=true via=raw input=\"0.75\"\n",
            ),
        );
    }

    #[test]
    fn replay_and_typed_reads_report_the_selected_value_and_its_source() {
        let mut out = Vec::new();
        write_read(
            &mut out,
            &RENDER_SCALE,
            Read::Raw(Some(OsStr::new("0.75"))),
            |_, value| value.map(|v| ValueEvidence::Accepted(v.into())),
        );
        write_read(
            &mut out,
            &RENDER_SCALE,
            Read::Resolved(&ValueEvidence::Default("unset".into())),
            |_, _| None,
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "observability: switch name=BAREMETAL_RENDER_SCALE recognized=true effective=0.75 read=true via=raw source=accepted\n",
                "observability: switch name=BAREMETAL_RENDER_SCALE recognized=true effective=unset read=true via=typed source=default\n",
            ),
        );
    }
}

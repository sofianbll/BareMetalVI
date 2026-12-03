//! Sample the last signaler of each wait object and report the busiest wait edges.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(test)]
thread_local! {
    static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[inline]
fn enabled() -> bool {
    #[cfg(test)]
    if TEST_ON.get() {
        return true;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var("BAREMETAL_TRACE_WAITS");
        let on = value.as_deref() == Ok("1");
        if !matches!(value, Err(std::env::VarError::NotPresent)) {
            tracing::info!("title wait trace: {}", u8::from(on));
        }
        let _ = report_options();
        on
    })
}

#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) enum Kind {
    Event,
    Sem,
    Mutex,
    Addr,
    Cond,
    Cs,
    Srw,
    Sleep,
    Multi,
    Timeout,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Sem => "sem",
            Self::Mutex => "mutex",
            Self::Addr => "addr",
            Self::Cond => "cond",
            Self::Cs => "cs",
            Self::Srw => "srw",
            Self::Sleep => "sleep",
            Self::Multi => "multi",
            Self::Timeout => "timeout",
        }
    }
}

type Edge = (u64, u64, Kind);
type Waits = HashMap<Edge, (u64, u64)>;

fn report_options() -> (usize, u64) {
    static OPTIONS: OnceLock<(usize, u64)> = OnceLock::new();
    *OPTIONS.get_or_init(|| {
        let read = |key: &str, default, min, max| {
            let raw = std::env::var(key);
            let value = raw
                .as_deref()
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(default)
                .clamp(min, max);
            if !matches!(raw, Err(std::env::VarError::NotPresent)) {
                tracing::info!("{key}={value}");
            }
            value
        };
        (
            read("BAREMETAL_TRACE_WAITS_TOP", 24, 8, 512) as usize,
            read("BAREMETAL_TRACE_WAITS_SKIP_IDLE_MS", 0, 0, u64::MAX),
        )
    })
}

#[derive(Default)]
struct Trace {
    last: Option<Instant>,
    names: HashMap<u64, String>,
    waits: Waits,
}

static TRACE: std::sync::LazyLock<Mutex<Trace>> = std::sync::LazyLock::new(Mutex::default);

thread_local! {
    static TID: u64 = {
        #[cfg(target_os = "macos")]
        let tid = {
            let mut id = 0;
            // SAFETY: zero selects the caller and the output is writable.
            if unsafe { libc::pthread_threadid_np(0, &mut id) } == 0 { id } else { 0 }
        };
        #[cfg(not(target_os = "macos"))]
        let tid = u64::from(baremetal_platform::thread::current_id());
        if let Some(name) = std::thread::current().name() {
            super::lock(&TRACE).names.insert(tid, name.replace(
                |c: char| c.is_control() || matches!(c, ';' | '(' | ')'), "_",
            ));
        }
        tid
    };
}

fn tid() -> u64 {
    TID.try_with(|id| *id).unwrap_or(0)
}

fn slot(key: usize) -> &'static AtomicU64 {
    static WAKERS: [AtomicU64; 4096] = [const { AtomicU64::new(0) }; 4096];
    let hash = (key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    &WAKERS[(hash >> 52) as usize]
}

#[inline]
pub(super) fn wake(key: usize) {
    if enabled() {
        slot(key).store(tid(), Relaxed);
    }
}

pub(super) fn waker(key: usize) -> u64 {
    slot(key).load(Relaxed)
}

#[inline]
pub(super) fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

#[inline]
pub(super) fn finish(start: Option<Instant>, kind: Kind, who: impl FnOnce() -> u64) {
    let Some(start) = start else { return };
    let elapsed = start.elapsed();
    if elapsed <= Duration::from_micros(20) {
        return;
    }
    record((tid(), who(), kind), start, elapsed);
}

fn record(edge: Edge, start: Instant, elapsed: Duration) {
    let mut trace = super::lock(&TRACE);
    let (n, ns) = trace.waits.entry(edge).or_default();
    *n += 1;
    *ns += elapsed.as_nanos() as u64;
    #[cfg(test)]
    if TEST_ON.get() {
        return;
    }
    let now = Instant::now();
    let window = now.duration_since(*trace.last.get_or_insert(start));
    if window >= Duration::from_secs(1) {
        trace.last = Some(now);
        let waits = std::mem::take(&mut trace.waits);
        let (top, skip_idle_ms) = report_options();
        let line = format_report(window, &waits, &trace.names, top, skip_idle_ms);
        drop(trace);
        tracing::info!("{line}");
    }
}

fn format_report(
    window: Duration,
    waits: &Waits,
    names: &HashMap<u64, String>,
    top: usize,
    skip_idle_ms: u64,
) -> String {
    let cutoff_ns = u128::from(skip_idle_ms) * 1_000_000;
    let mut entries: Vec<_> = waits
        .iter()
        .filter(|&(_, &(n, ns))| {
            cutoff_ns == 0 || u128::from(ns) <= cutoff_ns.saturating_mul(u128::from(n))
        })
        .collect();
    entries.sort_unstable_by_key(|&(&edge, &(_, ns))| (std::cmp::Reverse(ns), edge));
    let mut line = format!("title waits in the last {:.1} s: ", window.as_secs_f64());
    let kept = entries.len().min(top);
    for (i, (&(waiter, waker, kind), &(n, ns))) in entries.into_iter().take(kept).enumerate() {
        if i != 0 {
            line.push_str("; ");
        }
        let name = names.get(&waker).map_or("unknown", String::as_str);
        let _ = write!(
            line,
            "{waiter}<-{waker}({name}) {} n={n} ms={:.1}",
            kind.label(),
            ns as f64 / 1e6,
        );
    }
    let _ = write!(line, " ; kept={kept} of {}", waits.len());
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_trace_format_ranks_edges_by_blocked_time() {
        let waits = Waits::from([
            ((3, 0, Kind::Timeout), (2, 4_000_000)),
            ((3, 8, Kind::Event), (1, 25_500_000)),
        ]);
        let names = HashMap::from([(8, "signal thread".into())]);
        assert_eq!(
            format_report(Duration::from_secs(2), &waits, &names, 24, 0),
            "title waits in the last 2.0 s: 3<-8(signal thread) event n=1 ms=25.5; 3<-0(unknown) timeout n=2 ms=4.0 ; kept=2 of 2",
        );
        assert_eq!(
            format_report(Duration::from_secs(2), &waits, &names, 24, 20),
            "title waits in the last 2.0 s: 3<-0(unknown) timeout n=2 ms=4.0 ; kept=1 of 2",
        );
        assert_eq!(
            format_report(Duration::from_secs(2), &waits, &names, 1, 0),
            "title waits in the last 2.0 s: 3<-8(signal thread) event n=1 ms=25.5 ; kept=1 of 2",
        );
    }

    #[test]
    fn wait_trace_attributes_event_to_the_signaling_thread() {
        use super::super::{CloseHandle, CreateEventW, SetEvent, WaitForSingleObject};
        use std::ptr::null;
        let handle = CreateEventW(null(), 0, 0, null()) as usize;
        assert_ne!(handle, 0);
        TEST_ON.set(true);
        let waiter = tid();
        let (ready, go) = std::sync::mpsc::channel();
        let waker = std::thread::Builder::new()
            .name("test signal".into())
            .spawn(move || {
                TEST_ON.set(true);
                let id = tid();
                ready.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(30));
                assert_eq!(SetEvent(handle as *mut _), 1);
                id
            })
            .unwrap();
        go.recv().unwrap();
        let result = WaitForSingleObject(handle as *mut _, 1000);
        TEST_ON.set(false);
        let waker = waker.join().unwrap();
        assert_eq!(CloseHandle(handle as *mut _), 1);
        assert_eq!(result, 0);
        let (n, ns) = super::super::lock(&TRACE)
            .waits
            .remove(&(waiter, waker, Kind::Event))
            .unwrap();
        assert_eq!(n, 1);
        assert!(ns >= 20_000_000);
    }
}

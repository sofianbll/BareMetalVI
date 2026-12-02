//! Virtual reservations from the HLE's allocation table, not a Mach VM census.

use super::{REGIONS, Reservation, ReservationOrigin};
use std::sync::{OnceLock, TryLockError};
use std::time::Duration;

/// Starts the sampler at the first tracked reservation, only with the memory trace on.
pub(super) fn start() {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        let Ok(value) = baremetal_core::switches::TRACE_MEMORY.var() else {
            return;
        };
        let interval = period(&value);
        if let Err(error) = std::thread::Builder::new()
            .name("title-memory-trace".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(interval);
                    report();
                }
            })
        {
            tracing::warn!(%error, "observability: memory title virtual hle sampler failed");
        }
    });
}

fn period(value: &str) -> Duration {
    Duration::from_secs(
        value
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&n| n > 0)
            .unwrap_or(10),
    )
}

fn report() {
    let [win32_reserved_va_bytes, xmem_reserved_va_bytes] = {
        let regions = match REGIONS.try_lock() {
            Ok(regions) => regions,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        reservation_bytes(regions.values().copied())
    };
    tracing::info!(
        reserved_va_bytes = win32_reserved_va_bytes + xmem_reserved_va_bytes,
        win32_reserved_va_bytes,
        xmem_reserved_va_bytes,
        commit = "unavailable",
        "observability: memory title virtual hle"
    );
}

fn reservation_bytes(regions: impl IntoIterator<Item = Reservation>) -> [usize; 2] {
    let mut totals = [0; 2];
    for r in regions {
        let family = match r.origin {
            ReservationOrigin::Win32 => 0,
            ReservationOrigin::XMem => 1,
        };
        totals[family] += r.len;
    }
    totals
}

#[test]
fn totals_split_disjoint_reservations_by_their_creating_api() {
    use ReservationOrigin::{Win32, XMem};
    let region = |len, origin| Reservation { len, origin };
    assert_eq!(
        reservation_bytes([region(64, Win32), region(128, XMem), region(192, Win32)]),
        [256, 128]
    );
    assert_eq!(reservation_bytes([]), [0, 0]);
}

#[test]
fn interval_matches_the_gpu_memory_trace_values() {
    for value in ["", "0", "on", "-1", "10"] {
        assert_eq!(period(value), Duration::from_secs(10));
    }
    assert_eq!(period(" 15 "), Duration::from_secs(15));
}

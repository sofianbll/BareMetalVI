//! Opt-in recovery of the title's pool exhaustion traps, ported from the Wine handler.

#[cfg(any(target_arch = "x86_64", test))]
use super::context::{Context, EXCEPTION_BREAKPOINT, ExceptionRecord};
use super::unwind;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// `xor r, r` (`31 /r` or `33 /r`), including a REX prefix that extends
/// both register fields or neither. Memory operands and different registers do not match.
fn zeroes_a_register(behind: &[u8]) -> bool {
    let (rex, rest) = match behind {
        [rex @ 0x40..=0x4f, rest @ ..] => (*rex, rest),
        rest => (0, rest),
    };
    if (rex >> 2 & 1) != (rex & 1) {
        return false;
    }
    matches!(rest, [0x31 | 0x33, modrm, ..] if modrm >> 6 == 3 && (modrm >> 3 & 7) == (modrm & 7))
}

/// Whether `BAREMETAL_STEP_OVER` asks for `pool`. Read once.
fn enabled() -> bool {
    static POOLS: OnceLock<bool> = OnceLock::new();
    *POOLS.get_or_init(|| {
        baremetal_core::switches::STEP_OVER.var()
            .unwrap_or_default()
            .split(',')
            .any(|v| v.trim().eq_ignore_ascii_case("pool"))
    })
}

/// Runs on the host dispatcher, never inside the signal handler. Nothing
/// changes unless the switch includes `pool` and the trapped bytes match.
///
/// # Safety
/// The context/record describe the faulting thread; its image stays mapped.
#[cfg(target_arch = "x86_64")]
pub(super) unsafe fn step_over(ctx: &mut Context, rec: &ExceptionRecord) -> bool {
    // SAFETY: forwarded from the caller.
    enabled() && unsafe { step_over_pool(ctx, rec) }
}

/// The base of the registered image when the four bytes at `at` are the title's `int3; xor r, r`.
///
/// # Safety
/// The registered image containing `at` stays mapped.
unsafe fn pool_trap(at: usize) -> Option<usize> {
    let last = at.checked_add(3)?;
    let base = unwind::image_base_of(at)?;
    if unwind::image_base_of(last) != Some(base) {
        return None;
    }
    // SAFETY: all four bytes lie within the registered, mapped title image.
    let code = unsafe { std::slice::from_raw_parts(at as *const u8, 4) };
    (code[0] == 0xcc && zeroes_a_register(&code[1..])).then_some(base)
}

/// Counts a stepped-over trap and reports the first three and the powers of two.
fn stepped(at: usize, base: usize) {
    static STEPS: AtomicU64 = AtomicU64::new(0);
    let n = STEPS.fetch_add(1, Relaxed) + 1;
    if n <= 3 || n.is_power_of_two() {
        tracing::warn!(
            offset = format_args!("{:#x}", at - base),
            n,
            tid = format_args!("{:?}", std::thread::current().id()),
            "stepped over the title's pool breakpoint (BAREMETAL_STEP_OVER=pool)"
        );
    }
}

/// # Safety
/// As for `step_over`: the registered image containing the trap remains mapped.
#[cfg(any(target_arch = "x86_64", test))]
unsafe fn step_over_pool(ctx: &mut Context, rec: &ExceptionRecord) -> bool {
    if rec.code != EXCEPTION_BREAKPOINT || rec.flags & 1 != 0 {
        return false;
    }
    let at = rec.address;
    if ctx.rip != at as u64 && ctx.rip != at as u64 + 1 {
        return false;
    }
    // SAFETY: forwarded from the caller.
    let Some(base) = (unsafe { pool_trap(at) }) else {
        return false;
    };
    // signal.rs normalizes RIP to the int3. Leave the following xor to run,
    // producing the NULL return exactly as the title intended.
    ctx.rip = at as u64 + 1;
    stepped(at, base);
    // #28: which pool is empty, from the first trap's registers and stack.
    #[cfg(target_arch = "x86_64")]
    super::super::pool_trace::at_trap(ctx, at);
    true
}

/// The arm64 host's `step_over`: recompiled code reached the title's `int3` at host address `at` (`RT_INT3`).
/// True when the switch includes `pool` and the bytes match, and the code then runs on into the `xor`, as it does
/// after any instruction. No exception is raised: the title's handlers do not see this trap, and `pool_trace` is
/// not run (it needs the registers of an x86 context). #28
///
/// # Safety
/// As for `pool_trap`.
pub unsafe fn step_over_lifted(at: usize) -> bool {
    // SAFETY: forwarded from the caller.
    unsafe { lifted(enabled(), at) }
}

/// [`step_over_lifted`] with the switch given.
///
/// # Safety
/// As for `pool_trap`.
unsafe fn lifted(on: bool, at: usize) -> bool {
    if !on {
        return false;
    }
    // SAFETY: forwarded from the caller.
    let Some(base) = (unsafe { pool_trap(at) }) else {
        return false;
    };
    stepped(at, base);
    true
}

/// Whether `BAREMETAL_STEP_OVER` asks for `pool`.
pub fn step_over_asked() -> bool {
    enabled()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_same_register_xors_match() {
        for code in [
            &[0x31, 0xc0][..],
            &[0x33, 0xdb],
            &[0x48, 0x31, 0xc0],
            &[0x4d, 0x33, 0xff],
        ] {
            assert!(zeroes_a_register(code));
        }
        for code in [
            &[][..],
            &[0x31],
            &[0x31, 0xc1],
            &[0x31, 0x00],
            &[0x41, 0x31, 0xc0],
            &[0x44, 0x33, 0xc0],
            &[0x90, 0x31, 0xc0],
        ] {
            assert!(!zeroes_a_register(code));
        }
    }

    #[test]
    fn the_lifted_host_decides_by_address_and_the_switch_is_off_by_default() {
        let code = [0xccu8, 0x48, 0x31, 0xc0, 0xcc];
        let base = code.as_ptr() as usize;
        unwind::add_image(base, code.len(), None);
        // SAFETY: our registered, live byte array; no title code is executed.
        unsafe {
            assert_eq!(pool_trap(base), Some(base));
            assert_eq!(pool_trap(base + 1), None); // no int3 there
            assert_eq!(pool_trap(base + 4), None); // not enough bytes inside this image
            if baremetal_core::switches::STEP_OVER.var_os().is_none() {
                assert!(!step_over_lifted(base));
            }
            // With the switch on, the decision follows the bytes: yes for the trap, no for anything else.
            assert!(lifted(true, base));
            assert!(!lifted(true, base + 4));
            assert!(!lifted(false, base));
        }
        unwind::remove_image(base);
        // SAFETY: as above; the image is no longer registered.
        assert_eq!(unsafe { pool_trap(base) }, None);
    }

    #[test]
    fn pool_recovery_is_bounded_and_advances_only_rip() {
        let mut code = [0xccu8, 0x48, 0x31, 0xc0, 0xcc];
        let base = code.as_mut_ptr() as usize;
        unwind::add_image(base, code.len(), None);
        let mut ctx = Context::zeroed();
        ctx.rip = base as u64;
        ctx.gpr = [42; 16];
        let mut rec = ExceptionRecord::new(EXCEPTION_BREAKPOINT, 0, base);
        // SAFETY: our registered, live byte array; no title code is executed.
        unsafe {
            assert!(step_over_pool(&mut ctx, &rec));
            assert_eq!(ctx.rip, base as u64 + 1);
            assert_eq!(ctx.gpr, [42; 16]);
            assert!(step_over_pool(&mut ctx, &rec)); // already past int3
            assert_eq!(ctx.rip, base as u64 + 1);
            rec.code = super::super::context::EXCEPTION_ACCESS_VIOLATION;
            assert!(!step_over_pool(&mut ctx, &rec));
            rec.code = EXCEPTION_BREAKPOINT;
            rec.address = base + 4; // not enough bytes inside this image
            ctx.rip = rec.address as u64;
            assert!(!step_over_pool(&mut ctx, &rec));
            rec.address = base;
            ctx.rip = base as u64;
            code[0] = 0x90;
            assert!(!step_over_pool(&mut ctx, &rec));
            unwind::remove_image(base);
            assert!(!step_over_pool(&mut ctx, &rec));
        }
    }
}

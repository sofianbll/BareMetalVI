//! Lift a synthetic PE and run its DIV instructions on native ARM64.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

use std::{fmt::Write as _, fs, path::Path, process::Command};

use common::{compile_arm_only, repo_root, run, workdir};

const OPTION: &str = "BAREMETAL_LIFT_DIV64_HI_ZERO";
const UNIT: &str = "tu_00000.c";

fn put(pe: &mut [u8], at: usize, n: u32) {
    pe[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

fn pe() -> Vec<u8> {
    let bodies: &[&[u8]] = &[
        &[0x31, 0xd2, 0x48, 0xf7, 0xf1, 0xc3], // xor edx,edx; div rcx; ret (also enter at the DIV)
        &[0x53, 0x48, 0xf7, 0xf1, 0x5b, 0xc3], // push rbx; div rcx; pop rbx; ret
        &[0x53, 0x48, 0xf7, 0xf0, 0x5b, 0xc3], // div rax
        &[0x53, 0x48, 0xf7, 0xf2, 0x5b, 0xc3], // div rdx
        &[0x53, 0x48, 0xf7, 0x31, 0x5b, 0xc3], // div qword ptr [rcx]
        &[0x48, 0xf7, 0xf9, 0xc3],             // idiv rcx; ret
        &[0xf7, 0xf1, 0xc3],                   // div ecx; ret
    ];
    let mut pe = vec![0; 0x600];
    pe[..2].copy_from_slice(b"MZ");
    put(&mut pe, 0x3c, 0x80);
    pe[0x80..0x88].copy_from_slice(b"PE\0\0\x64\x86\x02\0");
    pe[0x94..0x9a].copy_from_slice(b"\xf0\0\x22\0\x0b\x02");
    let opt = 0x98;
    for (field, n) in [
        (16, 0x1000), (24, 0x4000_0000), (28, 1), (32, 0x1000), (36, 0x200),
        (56, 0x3000), (60, 0x200), (68, 3), (108, 16), (136, 0x2000),
        (140, 12 * bodies.len() as u32),
    ] {
        put(&mut pe, opt + field, n);
    }
    for (i, (name, flags)) in [(b".text\0\0\0", 0x6000_0020), (b".pdata\0\0", 0x4000_0040)].into_iter().enumerate() {
        let at = opt + 0xf0 + 40 * i;
        pe[at..at + 8].copy_from_slice(name);
        for (off, n) in [(8, 0x200), (12, 0x1000 * (i as u32 + 1)), (16, 0x200),
            (20, 0x200 * (i as u32 + 1)), (36, flags)] {
            put(&mut pe, at + off, n);
        }
    }
    pe[0x200..0x400].fill(0xcc);
    for (i, body) in bodies.iter().enumerate() {
        let at = 0x200 + 0x20 * i;
        let rva = 0x1000 + 0x20 * i as u32;
        pe[at..at + body.len()].copy_from_slice(body);
        let end = rva + body.len() as u32;
        let unwind = 0x80 + 0x20 * i;
        for (j, n) in [rva, end, 0x2000 + unwind as u32].into_iter().enumerate() {
            put(&mut pe, 0x400 + 12 * i + 4 * j, n);
        }
        let seh = (1..=4).contains(&i);
        pe[0x400 + unwind] = if seh { 9 } else { 1 };
        if seh {
            // Handler RVA and one scope record with an in-function landing pad at pop rbx.
            for (j, n) in [0x1000, 1, rva + 1, rva + 4, 1, rva + 4].into_iter().enumerate() {
                put(&mut pe, 0x404 + unwind + 4 * j, n);
            }
        }
    }
    pe
}

fn lift(dir: &Path, tag: &str, value: Option<&str>, tso: &str) -> std::path::PathBuf {
    let dest = dir.join(tag);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_baremetal-recomp"));
    cmd.arg("lift-split").arg(dir.join("input.exe")).arg(&dest).arg("2000").arg(dir.join("seeds.txt"))
        .env_remove(OPTION).env("BAREMETAL_LIFT_TSO", tso);
    for switch in ["WRITE_SPILL", "ABI_SPILL", "TAIL_ABI_SPILL", "FUSE_CMP_JL", "SEH_DELTA_SPILL"] {
        cmd.env_remove(format!("BAREMETAL_LIFT_{switch}"));
    }
    if let Some(value) = value {
        cmd.env(OPTION, value);
    }
    run(&mut cmd);
    dest
}

fn prepare(dir: &Path) {
    fs::write(dir.join("input.exe"), pe()).unwrap();
    fs::write(dir.join("seeds.txt"), "0x1002\n").unwrap();
}

#[test]
fn disabled_matches_the_pre_change_c() {
    let dir = workdir("div64_hi_zero_off");
    prepare(&dir);
    let off = lift(&dir, "unset", None, "default");
    let zero = lift(&dir, "zero", Some("0"), "default");
    for name in [UNIT, "table.c", "rt.h", "rt_unit.c", "rt_host.c"] {
        assert_eq!(fs::read(off.join(name)).unwrap(), fs::read(zero.join(name)).unwrap(), "{name}");
    }
    // Complete unit captured at 6aca0f0f, before adding the option.
    assert_eq!(fs::read_to_string(off.join(UNIT)).unwrap(), include_str!("fixtures/div64_hi_zero_before.c"));
}

fn cases() -> String {
    let max = u64::MAX;
    let mut rows = String::new();
    // entry RVA, initial RDX, RAX, RCX or memory value, fault (0=none, 1=zero, 2=overflow, 3=memory).
    for (entry, hi, lo, d, fault) in [
        (0x1000, 1, max, 7, 0), (0x1002, 0, max, 7, 0), (0x1002, 1, 0, 2, 0),
        (0x1020, 0, max, 1, 0), (0x1020, 0, max - 1, max, 0), (0x1020, max - 1, max, max, 0),
        (0x1020, 0, 13, 0, 1), (0x1020, 1, 13, 0, 1), (0x1020, 7, 13, 7, 2),
        (0x1040, 0, max, 0, 0), (0x1040, 1, 7, 0, 0), (0x1040, 0, 0, 0, 1),
        (0x1060, 0, 13, 0, 1), (0x1060, 1, 13, 0, 2),
        (0x1080, 0, max, 7, 0), (0x1080, 0, max, 7, 3),
    ] {
        let (q, r) = if entry == 0x1060 {
            (lo, hi) // DIV RDX always faults; resume at pop, without a division.
        } else {
            let h = if entry == 0x1000 || fault == 2 { 0 } else { hi };
            let low = if entry == 0x1040 && fault == 1 { 3 } else { lo };
            let divisor = if entry == 0x1040 { low } else if fault == 1 { 3 } else { d };
            let n = (u128::from(h) << 64) | u128::from(low);
            (u64::try_from(n / u128::from(divisor)).unwrap(), (n % u128::from(divisor)) as u64)
        };
        writeln!(rows, "{{ {entry:#x}, {fault}, {hi}ull, {lo}ull, {d}ull, {q}ull, {r}ull }},").unwrap();
    }
    rows
}

#[test]
fn divides_faults_and_resumes_on_arm64() {
    let driver = repo_root().join("crates/baremetal-recomp/tests/fixtures/div64_hi_zero.c");
    for (tso, define) in [("default", "-DRT_TSO"), ("strict", "-DRT_TSO_ALL"), ("relaxed", "-DRT_TSO")] {
        let dir = workdir(&format!("div64_hi_zero_{tso}"));
        prepare(&dir);
        let off = lift(&dir, "off", Some("0"), tso);
        let on = lift(&dir, "on", Some("1"), tso);
        for lifted in [&off, &on] {
            fs::write(lifted.join("cases.h"), cases()).unwrap();
            compile_arm_only(lifted, &[driver.clone(), UNIT.into(), "table.c".into()], &[
                define, "-mcpu=apple-m1", "-DRT_NEON_HELPERS", "-mllvm", "-disable-machine-sink",
                "-mllvm", "-enable-misched=false", "-w",
            ]);
            run(&mut Command::new(lifted.join("drv_arm")));
        }
        let reference = fs::read_to_string(off.join(UNIT)).unwrap();
        let active = fs::read_to_string(on.join(UNIT)).unwrap();
        let mut fast = 0;
        let mut restored = String::new();
        for line in active.lines() {
            if line.starts_with("if (r2 == 0) { u64 lo = r0, d = ") {
                fast += 1;
                let (_, wide) = line.split_once(" } else { ").unwrap();
                writeln!(restored, "{{ {wide}").unwrap();
            } else {
                writeln!(restored, "{line}").unwrap();
            }
        }
        assert_eq!(fast, 5); // Clear and direct entry, plus RCX, RAX and RDX with landing pads.
        assert_eq!(restored, reference); // All wide bodies and ineligible instructions stay unchanged.
    }
}

//! Synthetic PE32+ leaves: exercise lift-split and run its actual C on ARM64, without Rosetta.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

use std::{fs, path::{Path, PathBuf}, process::Command};

use iced_x86::code_asm::*;

use common::{run, workdir};

const BASE: u64 = 0x140000000;
const OPTION: &str = "BAREMETAL_LIFT_FUSE_CMP_JL";
const UNIT: &str = "tu_00000.c";
const CFLAGS: &[&str] = &["-arch", "arm64", "-O2", "-ffp-contract=off", "-mcpu=apple-m4",
    "-mllvm", "-disable-machine-sink", "-mllvm", "-enable-misched=false", "-DRT_TSO", "-DRT_NEON_HELPERS", "-Wno-unused", "-w"];

fn code(fall_test: bool, taken_test: bool) -> Vec<u8> {
    let mut a = CodeAssembler::new(64).unwrap();
    let mut taken = a.create_label();
    if !taken_test {
        a.test(ecx, ecx).unwrap(); // Defined flags even when the mutation wrongly skips the cmp.
    }
    a.cmp(ecx, edx).unwrap();
    a.jl(taken).unwrap();
    if fall_test {
        a.test(ecx, ecx).unwrap();
    }
    a.mov(eax, r8d).unwrap();
    a.ret().unwrap();
    a.set_label(&mut taken).unwrap();
    if taken_test {
        a.test(edx, edx).unwrap();
        a.mov(eax, r9d).unwrap();
    } else {
        a.setl(al).unwrap();
    }
    a.ret().unwrap();
    a.assemble(BASE + 0x1000).unwrap()
}

fn put(pe: &mut [u8], at: usize, value: u32) {
    pe[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn pe(code: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 0x600];
    b[..2].copy_from_slice(b"MZ");
    put(&mut b, 0x3c, 0x80);
    b[0x80..0x84].copy_from_slice(b"PE\0\0");
    put(&mut b, 0x84, 0x0002_8664); // AMD64, two sections.
    put(&mut b, 0x94, 0x0022_00f0); // Optional header size, executable.
    let opt = 0x98;
    for (field, value) in [(0, 0x20b), (16, 0x1000), (20, 0x1000), (32, 0x1000), (36, 0x200),
        (56, 0x3000), (60, 0x200), (68, 3), (108, 16)] {
        put(&mut b, opt + field, value);
    }
    b[opt + 24..opt + 32].copy_from_slice(&BASE.to_le_bytes());
    for (n, (name, width, flags)) in [(b".text\0\0\0", code.len() as u32, 0x6000_0020), (b".pdata\0\0", 0x20, 0x4000_0040)].into_iter().enumerate() {
        let s = opt + 0xf0 + 40 * n;
        b[s..s + 8].copy_from_slice(name);
        for (off, value) in [(8, width), (12, 0x1000 * (n as u32 + 1)), (16, 0x200),
            (20, 0x200 * (n as u32 + 1)), (36, flags)] {
            put(&mut b, s + off, value);
        }
    }
    b[0x200..0x200 + code.len()].copy_from_slice(code);
    b
}

fn lift(dir: &Path, tag: &str, pe: &[u8], value: Option<&str>) -> PathBuf {
    let path = dir.join(format!("{tag}.exe"));
    let dest = dir.join(tag);
    fs::write(&path, pe).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_baremetal-recomp"));
    cmd.args(["lift-split"]).arg(&path).arg(&dest).arg("2000")
        .env_remove(OPTION).env_remove("BAREMETAL_LIFT_WRITE_SPILL")
        .env_remove("BAREMETAL_LIFT_ABI_SPILL").env_remove("BAREMETAL_LIFT_TSO");
    let known = dir.join("known.txt");
    if known.exists() {
        cmd.arg("--known").arg(known);
    }
    if let Some(value) = value {
        cmd.env(OPTION, value);
    }
    run(&mut cmd);
    dest
}

fn same_files(a: &Path, b: &Path) {
    let files = |dir: &Path| fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(files(a), files(b));
    for name in files(a) {
        assert_eq!(fs::read(a.join(&name)).unwrap(), fs::read(b.join(&name)).unwrap(), "{name:?}");
    }
}

const DRIVER: &str = r#"
#include "rt.h"
void f_1000(Cpu *);
int main(void) {
  const u64 inputs[][3] = {
#ifdef LIVE_TAKEN_FLAGS
    {0, 1, 1}, /* jl takes the branch and setl must still read cmp's flags. */
#else
    {0, 1, 17}, {1, 0, 42}, {0, 0, 42},
    {0x80000000u, 0x7fffffffu, 17}, {0x7fffffffu, 0x80000000u, 42},
    {0xf2345678ffffffffull, 0x0123456700000000ull, 17},
    {0x0123456700000000ull, 0xf2345678ffffffffull, 42},
    {0xf234567880000000ull, 0x0123456780000000ull, 42},
#endif
  };
  for (size_t i = 0; i < sizeof inputs / sizeof *inputs; ++i) {
    Cpu cpu = {0};
    cpu.r[1] = inputs[i][0]; cpu.r[2] = inputs[i][1];
    cpu.r[8] = 0xaaaaaaaa0000002aull; cpu.r[9] = 0xbbbbbbbb00000011ull;
    f_1000(&cpu);
    if (cpu.r[0] != inputs[i][2]) {
      fprintf(stderr, "(%llx,%llx): Cpu.r[0]=%llu, expected %llu\n",
              inputs[i][0], inputs[i][1], cpu.r[0], inputs[i][2]);
      return 1;
    }
  }
  return 0;
}
"#;

fn run_arm(dir: &Path, lifted: &Path, live_taken_flags: bool) {
    let driver = dir.join("driver.c");
    let bin = lifted.with_extension("native");
    fs::write(&driver, DRIVER).unwrap();
    let mut cc = Command::new("clang");
    cc.args(CFLAGS).arg("-I").arg(lifted);
    if live_taken_flags {
        cc.arg("-DLIVE_TAKEN_FLAGS");
    }
    run(cc.arg(driver).arg(lifted.join(UNIT)).arg(lifted.join("table.c")).arg(lifted.join("rt_host.c")).arg("-o").arg(&bin));
    run(&mut Command::new(bin));
}

#[test]
fn fused_and_reference_run_on_arm64() {
    let dir = workdir("fuse_cmp_jl");
    let pe = pe(&code(true, true));
    let off = lift(&dir, "unset", &pe, None);
    let zero = lift(&dir, "zero", &pe, Some("0"));
    let on = lift(&dir, "on", &pe, Some("1"));
    same_files(&off, &zero);
    // Complete unit captured before the option was added.
    assert_eq!(fs::read_to_string(off.join(UNIT)).unwrap(), include_str!("fixtures/fuse_cmp_jl.c"));
    for name in ["table.c", "rt.h", "rt_host.c", "rt_unit.c"] {
        assert_eq!(fs::read(off.join(name)).unwrap(), fs::read(on.join(name)).unwrap(), "{name}");
    }
    let fused = fs::read_to_string(on.join(UNIT)).unwrap();
    assert!(fused.contains(" ^ 0x80000000u) < ") && !fused.contains("F.k = FK_SUB"), "{fused}");
    run_arm(&dir, &off, false);
    run_arm(&dir, &on, false);
}

#[test]
fn live_taken_flags_are_not_removed() {
    let dir = workdir("fuse_cmp_jl_live");
    let pe = pe(&code(true, false));
    let on = lift(&dir, "on", &pe, Some("1"));
    run_arm(&dir, &on, true); // (0,1) must fail here if the taken-target guard is removed.
    let off = lift(&dir, "off", &pe, None);
    run_arm(&dir, &off, true);
    same_files(&off, &on);
}

#[test]
fn split_refuses_missing_fallthrough_test_and_unsafe_pe_ranges() {
    let dir = workdir("fuse_cmp_jl_refused");
    let unchanged = |tag: &str, data: &[u8]| {
        let off = lift(&dir, &format!("{tag}-off"), data, None);
        let on = lift(&dir, &format!("{tag}-on"), data, Some("1"));
        same_files(&off, &on);
        assert!(fs::read_to_string(on.join(UNIT)).unwrap().contains("F.k = FK_SUB"), "{tag}");
    };
    unchanged("fallthrough", &pe(&code(false, true)));
    let code = code(true, true);
    let mut data = pe(&code);
    put(&mut data, 0x98 + 0xf0 + 36, 0xe000_0020);
    unchanged("writeable", &data);
    let mut data = pe(&code);
    let dir_at = 0x98 + 112 + 3 * 8;
    put(&mut data, dir_at, 0x2000);
    put(&mut data, dir_at + 4, 12);
    put(&mut data, 0x400, 0x1000);
    put(&mut data, 0x404, 0x1000 + code.len() as u32);
    put(&mut data, 0x408, 0x200c);
    put(&mut data, 0x40c, 1); // No handlers or pads, but still a RUNTIME_FUNCTION.
    unchanged("pdata", &data);
    data[0x400..0x410].fill(0);
    put(&mut data, dir_at + 4, 11);
    unchanged("partial-record", &data);
    put(&mut data, dir_at + 4, 0x204); // A whole number of records, more than the section backs.
    unchanged("truncated", &data);
    put(&mut data, dir_at + 4, 0);
    unchanged("half-empty-directory", &data);

    // An earlier .pdata interval covers the leaf even though the next one ends before it.
    let mut body = vec![0xcc; 0x40];
    body[0] = 0xc3;
    body[0x10] = 0xc3;
    body[0x20..0x20 + code.len()].copy_from_slice(&code);
    let mut data = pe(&body);
    put(&mut data, 0x98 + 16, 0x1020);
    put(&mut data, dir_at, 0x2000);
    put(&mut data, dir_at + 4, 24);
    for (n, value) in [0x1000, 0x1040, 0x2018, 0x1010, 0x1011, 0x2018, 1].into_iter().enumerate() {
        put(&mut data, 0x400 + 4 * n, value);
    }
    let on = lift(&dir, "disjoint", &{
        let mut data = data.clone();
        put(&mut data, 0x404, 0x1001);
        data
    }, Some("1"));
    assert!(fs::read_to_string(on.join(UNIT)).unwrap().contains("0x80000000u"));
    fs::write(dir.join("known.txt"), "0x1010\n").unwrap(); // Exercise the guard even if the overlap is known.
    unchanged("overlap", &data);
}

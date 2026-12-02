//! Synthetic PE32+ bodies, with no cross toolchain or Rosetta probe.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::{compile_arm_only, run, workdir};

const TEXT: usize = 0x200;
const DATA: usize = 0x400;
const PDATA: usize = 0x600;
const SOURCE: u32 = 0x1000;
const TARGET: u32 = 0x1040;
const OTHER: u32 = 0x1080;
const SLOT: u32 = 0x2008;
const TARGET_BODY: &[u8] = &[0x48, 0x89, 0xc8, 0xc3]; // mov rax, rcx; ret
const IMPORT_DIR: usize = 0x98 + 112 + 8;
const EXCEPTION_DIR: usize = 0x98 + 112 + 3 * 8;
const SWITCH: &str = "BAREMETAL_LIFT_TAIL_ABI_SPILL";

fn word(pe: &mut [u8], at: usize, n: u32) {
    pe[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

fn pe(source: &[u8], target: &[u8], other: &[u8]) -> Vec<u8> {
    let mut pe = vec![0; 0x800];
    pe[..2].copy_from_slice(b"MZ");
    word(&mut pe, 0x3c, 0x80);
    pe[0x80..0x88].copy_from_slice(b"PE\0\0\x64\x86\x03\0");
    pe[0x94..0x9a].copy_from_slice(b"\xf0\0\x22\0\x0b\x02");
    let opt = 0x98;
    for (field, n) in [
        (16, SOURCE), (24, 0x4000_0000), (28, 1), (32, 0x200), (36, 0x200),
        (56, 0x2400), (60, 0x200), (68, 3), (108, 16),
    ] {
        word(&mut pe, opt + field, n);
    }
    word(&mut pe, EXCEPTION_DIR, 0x2200);
    word(&mut pe, EXCEPTION_DIR + 4, 36);
    for (i, (name, rva, flags)) in [(b".text", 0x1000, 0x6000_0020), (b".data", 0x2000, 0xc000_0040), (b".pdat", 0x2200, 0x4000_0040)].into_iter().enumerate() {
        let at = opt + 0xf0 + i * 40;
        pe[at..at + 5].copy_from_slice(name);
        for (off, n) in [(8, 0x200), (12, rva), (16, 0x200), (20, (TEXT + i * 0x200) as u32), (36, flags)] {
            word(&mut pe, at + off, n);
        }
    }
    pe[TEXT..TEXT + 0x200].fill(0xcc);
    for (i, (rva, body)) in [(SOURCE, source), (TARGET, target), (OTHER, other)].into_iter().enumerate() {
        let at = (rva - SOURCE) as usize + TEXT;
        pe[at..at + body.len()].copy_from_slice(body);
        word(&mut pe, PDATA + i * 12, rva);
        word(&mut pe, PDATA + i * 12 + 4, rva + body.len() as u32);
        word(&mut pe, PDATA + i * 12 + 8, 0x2240 + i as u32 * 0x20);
        pe[PDATA + 0x40 + i * 0x20] = 1; // UNWIND_INFO v1, no flags, no unwind codes
    }
    pe
}

fn rel32(code: &mut Vec<u8>, at: u32, to: u32) {
    code.extend_from_slice(&to.wrapping_sub(at + code.len() as u32 + 4).to_le_bytes());
}

fn load(at: u32, slot: u32) -> Vec<u8> {
    let mut code = vec![0x48, 0x8b, 0x0d];
    rel32(&mut code, at, slot);
    code
}

fn direct(mut code: Vec<u8>, at: u32, to: u32) -> Vec<u8> {
    code.push(0xe9);
    rel32(&mut code, at, to);
    code
}

fn normal_pe(slot: u32) -> Vec<u8> {
    pe(&direct(load(SOURCE, slot), SOURCE, TARGET), TARGET_BODY, &direct(vec![0x5b], OTHER, TARGET))
}

fn lift(dir: &Path, tag: &str, value: Option<&str>, split: Option<&str>, args: &[&str], env: &[(&str, &str)]) -> Vec<String> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_baremetal-recomp"));
    cmd.env_remove(SWITCH)
        .env_remove("BAREMETAL_LIFT_WRITE_SPILL")
        .env_remove("BAREMETAL_LIFT_ABI_SPILL")
        .env_remove("BAREMETAL_LIFT_TSO");
    if let Some(value) = value {
        cmd.env(SWITCH, value);
    }
    let out = dir.join(format!("{tag}-{}", split.unwrap_or("mono")));
    cmd.arg(if split.is_some() { "lift-split" } else { "lift" }).arg(dir.join("input.exe")).arg(&out);
    if let Some(per_unit) = split {
        cmd.arg(per_unit);
    }
    run(cmd.args(args).envs(env.iter().copied()));
    if split.is_none() {
        return vec![fs::read_to_string(out).unwrap()];
    }
    let mut paths: Vec<_> = fs::read_dir(out).unwrap().map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "c")).collect();
    paths.sort_unstable();
    paths.iter().map(|p| fs::read_to_string(p).unwrap()).collect()
}

#[test]
fn tail_abi_spill_absent_and_zero_keep_the_old_c() {
    let dir = workdir("tail_abi_spill_off");
    fs::write(dir.join("input.exe"), normal_pe(SLOT)).unwrap();
    for split in [None, Some("20"), Some("1")] {
        let absent = lift(&dir, "absent", None, split, &[], &[]);
        let zero = lift(&dir, "zero", Some("0"), split, &[], &[]);
        assert_eq!(absent, zero);
        let c = absent.join("");
        assert!(c.contains(concat!(
            "void f_1000(Cpu *c) { FUNC_PROLOGUE();\n",
            "r1 = sld64(H(0x140002008ull));\n",
            "{ SPILL(); f_1040(c); return; }\n",
            "rt_trap(\"fell off end of function\"); }\n",
        )), "source body changed");
    }
}

const FULL_TAIL: &str = "{ SPILL(); f_1040(c); return; }";
const NARROW_TAIL: &str = "__asm__ volatile(\"\" ::: \"memory\");\n{ SPILL_CALL(); f_1040(c); return; }";

#[test]
fn all_three_lift_options_preserve_results_on_the_same_pe() {
    let dir = workdir("combined_lift_options");
    let seh = [
        0x48, 0x8b, 0x44, 0x24, 8,  // mov rax, [rsp+8]
        0x48, 0x8b, 0x54, 0x24, 16, // mov rdx, [rsp+16]
        0xc3,                      // ret (landing pad)
    ];
    let mut image = pe(&direct(load(SOURCE, SLOT), SOURCE, TARGET), TARGET_BODY, &seh);
    for (i, n) in [9, TARGET, 1, OTHER, OTHER + 10, 1, OTHER + 10].into_iter().enumerate() {
        word(&mut image, PDATA + 0x80 + i * 4, n); // EHANDLER, handler RVA and one scope record.
    }
    let leaf = [
        0x39, 0xd1, 0x7c, 6,                   // cmp ecx, edx; jl taken
        0x85, 0xc9, 0x44, 0x89, 0xc0, 0xc3,   // test ecx, ecx; mov eax, r8d; ret
        0x85, 0xd2, 0x44, 0x89, 0xc8, 0xc3,   // taken: test edx, edx; mov eax, r9d; ret
    ];
    word(&mut image, 0x98 + 16, SOURCE + 0xc0); // Seed the leaf without a .pdata record.
    image[TEXT + 0xc0..][..leaf.len()].copy_from_slice(&leaf);
    fs::write(dir.join("input.exe"), image).unwrap();
    let run_variant = |value| {
        let c = lift(&dir, value, Some(value), Some("20"), &[], &[
            ("BAREMETAL_LIFT_FUSE_CMP_JL", value),
            ("BAREMETAL_LIFT_SEH_DELTA_SPILL", value),
        ]).join("");
        for marker in [" ^ 0x80000000u) < ", "goto mark_140001085;", NARROW_TAIL] {
            assert_eq!(c.contains(marker), value == "1", "{marker}");
        }
        let out = dir.join(format!("{value}-20"));
        fs::write(out.join("driver.c"), r#"
#include "rt.h"
void f_1000(Cpu *), f_1080(Cpu *), f_10c0(Cpu *);
int main(void) {
    static _Alignas(8) u8 image[0x2400];
    u64 data = 17, stack[] = {0, 23, 31};
    memcpy(image + 0x2008, &data, sizeof data);
    rt_init(image, sizeof image);
    Cpu tail = {0}, seh = {0}, leaf = {0};
    tail.r[4] = seh.r[4] = leaf.r[4] = (u64)stack;
    leaf.r[1] = 1; leaf.r[2] = 2; leaf.r[8] = 37; leaf.r[9] = 41;
    f_1000(&tail);
    f_1080(&seh);
    f_10c0(&leaf);
    printf("%llu %llu %llu %llu\n", tail.r[0], seh.r[0], seh.r[2], leaf.r[0]);
    return 0;
}
"#).unwrap();
        compile_arm_only(&out, &["driver.c", "table.c", "tu_00000.c"], &["-DRT_TSO"]);
        run(&mut Command::new(out.join("drv_arm")))
    };
    let baseline = run_variant("0");
    assert_eq!(baseline, "17 23 31 41\n");
    assert_eq!(run_variant("1"), baseline);
}

#[test]
fn tail_abi_spill_keeps_full_spill_for_import_slots() {
    let dir = workdir("tail_abi_spill_import");
    for slot in [SLOT, SLOT + 1] {
        let mut data = pe(&direct(load(SOURCE, slot), SOURCE, TARGET), TARGET_BODY, &[0xc3]);
        word(&mut data, IMPORT_DIR, 0x2040);
        word(&mut data, IMPORT_DIR + 4, 40);
        word(&mut data, DATA + 0x40, 0x2080); // Import lookup table.
        word(&mut data, DATA + 0x4c, 0x20a0); // DLL name.
        word(&mut data, DATA + 0x50, SLOT); // Import address table.
        word(&mut data, DATA + 0x80, 0x20b0); // Hint/name entry.
        word(&mut data, DATA + 8, 0x20b0);
        data[DATA + 0xa0..DATA + 0xa6].copy_from_slice(b"t.dll\0");
        data[DATA + 0xb2..DATA + 0xb8].copy_from_slice(b"alpha\0");
        fs::write(dir.join("input.exe"), data).unwrap();
        for split in [None, Some("20")] {
            let c = lift(&dir, "import", Some("1"), split, &[], &[]).join("");
            assert!(c.contains(FULL_TAIL) && !c.contains(NARROW_TAIL), "IAT load at {slot:#x}, split={split:?}");
        }
    }
}

#[test]
fn tail_abi_spill_changes_only_the_proven_site() {
    let dir = workdir("tail_abi_spill_on");
    let mut short = load(SOURCE, SLOT);
    short.extend_from_slice(&[0xeb, (TARGET - SOURCE - 9) as u8]);
    let moves = [0x49, 0x89, 0xc0, 0x66, 0x44, 0x89, 0xc0, 0xc3]; // mov r8,rax; mov ax,r8w; ret
    for data in [normal_pe(SLOT), pe(&short, &[0xc3], &[0xc3]), pe(&short, &moves, &[0xc3])] {
        fs::write(dir.join("input.exe"), data).unwrap();
        for split in [None, Some("20"), Some("1")] {
            let off = lift(&dir, "off", Some("0"), split, &[], &[]);
            let on = lift(&dir, "on", Some("1"), split, &[], &[]);
            let expected: Vec<_> = off.iter().map(|c| {
                if let Some((before, definition)) = c.split_once("void f_1000(Cpu *c) {") {
                    format!("{before}__attribute__((noinline)) void f_1000(Cpu *c) {{{}", definition.replacen(FULL_TAIL, NARROW_TAIL, 1))
                } else {
                    c.clone()
                }
            }).collect();
            if split == Some("1") {
                assert_eq!(on, off, "target is in another unit");
            } else {
                assert_ne!(expected, off);
                assert!(on.iter().any(|c| c.contains(NARROW_TAIL)), "missing barrier or narrow tail");
                assert_eq!(on, expected, "only the proven source may change");
                assert_eq!(on, lift(&dir, "on-abi", Some("1"), split, &[], &[("BAREMETAL_LIFT_ABI_SPILL", "1")]));
            }
        }
    }
}

#[test]
fn tail_abi_spill_falls_back_on_doubt() {
    let dir = workdir("tail_abi_spill_fallback");
    let load_jmp = direct(load(SOURCE, SLOT), SOURCE, TARGET);
    let variant = |src: &[u8], dst: &[u8]| pe(src, dst, &[0xc3]);
    let mut cases = vec![];
    let mut change = |name, offset, n| {
        let mut data = normal_pe(SLOT);
        word(&mut data, offset, n);
        cases.push((name, data));
    };
    change("source with an unreadable unwind RVA", PDATA + 8, 0x2400);
    change("target with an unreadable unwind RVA", PDATA + 20, 0x2400);
    change("source with an exception flag", PDATA + 0x40, 0x09);
    change("target with a termination flag", PDATA + 0x60, 0x11);
    change("target with an unknown unwind version", PDATA + 0x60, 3);
    change("source with unwind codes", PDATA + 0x40, 0x0001_0001);
    change("source with unwind RVA zero", PDATA + 8, 0);
    change("discovery alone", EXCEPTION_DIR + 4, 0);
    change("partial exception directory", EXCEPTION_DIR + 4, 37);
    change("overlapping extents", PDATA + 4, TARGET + 1);
    change("writable code section", 0x98 + 0xf0 + 36, 0xe000_0020);
    change("load crosses the virtual extent", 0x98 + 0xf0 + 40 + 8, 0x0f);
    // A real scope entry resumes at the source's jump.
    let mut pad = normal_pe(SLOT);
    for (i, n) in [9, OTHER, 1, SOURCE, SOURCE + 12, 1, SOURCE + 7].into_iter().enumerate() {
        word(&mut pad, PDATA + 0x40 + i * 4, n);
    }
    cases.push(("source with a landing pad", pad));
    // The third runtime function is a chained part of the target instead of a separate body.
    let mut chain = variant(&load_jmp, TARGET_BODY);
    word(&mut chain, PDATA + 0x80, 0x21);
    word(&mut chain, PDATA + 0x84, TARGET);
    word(&mut chain, PDATA + 0x88, TARGET + 4);
    word(&mut chain, PDATA + 0x8c, 0x2260);
    cases.push(("chained target", chain));
    cases.extend([
        ("executable load data", normal_pe(0x1100)),
        ("load crosses sections", normal_pe(0x21fc)),
        ("secondary source entry", pe(&load_jmp, TARGET_BODY, &direct(vec![], OTHER, SOURCE + 7))),
        ("secondary target entry", pe(&load_jmp, TARGET_BODY, &direct(vec![], OTHER, TARGET + 3))),
        ("jump to secondary target", variant(&direct(load(SOURCE, SLOT), SOURCE, TARGET + 3), TARGET_BODY)),
        ("self jump", variant(&direct(load(SOURCE, SLOT), SOURCE, SOURCE), TARGET_BODY)),
        ("prefixed load", variant(&[&[0x2e][..], &direct(load(SOURCE + 1, SLOT), SOURCE + 1, TARGET)].concat(), TARGET_BODY)),
        ("prefixed target move", variant(&load_jmp, &[0x2e, 0x48, 0x89, 0xc8, 0xc3])),
        ("nonvolatile target register", variant(&load_jmp, &[0x48, 0x89, 0xd8, 0xc3])),
        ("target ret immediate", variant(&load_jmp, &[0xc2, 8, 0])),
        ("target touches memory", variant(&load_jmp, &[0x48, 0x8b, 0x01, 0xc3])),
        ("source VEX", variant(&direct([&[0xc5, 0xf8, 0x77][..], &load(SOURCE + 3, SLOT)].concat(), SOURCE, TARGET), TARGET_BODY)),
        ("target VEX", variant(&load_jmp, &[0xc5, 0xf8, 0x77, 0xc3])),
        ("dispatcher to a non-entry", variant(&direct(load(SOURCE, SLOT), SOURCE, SLOT), TARGET_BODY)),
        ("incomplete decode", variant(&[&load_jmp[..], &[0x0f]].concat(), TARGET_BODY)),
        ("pruned instruction", variant(&[&load_jmp[..], &[0x0f, 0x05]].concat(), TARGET_BODY)),
        ("indirect jump", variant(&[&load(SOURCE, SLOT)[..], &[0xff, 0xe0]].concat(), TARGET_BODY)),
        ("indirect jump through a slot", variant(&[&load(SOURCE, SLOT)[..], &[0xff, 0x25, 0, 0, 0, 0]].concat(), TARGET_BODY)),
    ]);
    let mut jcc = load(SOURCE, SLOT);
    jcc.extend_from_slice(&[0x0f, 0x84]);
    rel32(&mut jcc, SOURCE, TARGET);
    jcc.push(0xc3);
    cases.push(("conditional branch", variant(&jcc, TARGET_BODY)));
    let mut fall = variant(&load(SOURCE, SLOT), TARGET_BODY);
    fall[TEXT + 7..TEXT + 11].copy_from_slice(TARGET_BODY);
    word(&mut fall, PDATA + 12, SOURCE + 7);
    word(&mut fall, PDATA + 16, SOURCE + 11);
    cases.push(("fallthrough", fall));
    // lea rdx,[rip+table]; jmp [rdx+rax*8]; two local ret cases.
    let mut table = vec![0x48, 0x8d, 0x15];
    rel32(&mut table, SOURCE, SLOT);
    table.extend_from_slice(&[0xff, 0x24, 0xc2, 0xc3, 0xc3]);
    let mut table = variant(&table, TARGET_BODY);
    for (i, target) in [0x14000100au64, 0x14000100b].into_iter().enumerate() {
        table[0x408 + 8 * i..0x410 + 8 * i].copy_from_slice(&target.to_le_bytes());
    }
    cases.push(("jump table", table));

    // These intentionally malformed controls can have pre-existing static findings; compare the old and new emission.
    let known = dir.join("known");
    fs::write(&known, "1000\n1007\n1040\n1041\n1043\n1080\n2008\n").unwrap();
    let args = ["--known", known.to_str().unwrap()];
    for (name, data) in cases {
        fs::write(dir.join("input.exe"), data).unwrap();
        for split in [None, Some("20")] {
            let off = lift(&dir, "off", Some("0"), split, &args, &[]);
            if name == "jump table" {
                assert!(off.iter().any(|c| c.contains("JT:; switch")));
            }
            assert_eq!(lift(&dir, "on", Some("1"), split, &args, &[]), off, "{name}, split={split:?}");
        }
    }
    fs::write(dir.join("input.exe"), normal_pe(SLOT)).unwrap();
    for split in [None, Some("20")] {
        for mode in ["on", "check"] {
            let args = ["--host-lib", mode];
            assert_eq!(lift(&dir, "on", Some("1"), split, &args, &[]), lift(&dir, "off", Some("0"), split, &args, &[]));
        }
        for mode in ["1", "check"] {
            let env = [("BAREMETAL_LIFT_WRITE_SPILL", mode)];
            assert_eq!(lift(&dir, "on", Some("1"), split, &[], &env), lift(&dir, "off", Some("0"), split, &[], &env));
        }
    }
}

const DRIVER: &str = r#"
#include "rt.h"
void f_1000(Cpu *);
void f_1080(Cpu *);
static _Alignas(8) u8 image[0x2400];

int main(int argc, char **argv) {
    unsigned slot = strtoul(argv[1], 0, 0);
    u64 data = 0x1122334455667788ull, stack[] = {0x8877665544332211ull, 0};
    memcpy(image + slot, &data, sizeof data);
    rt_init(image, sizeof image);
    Cpu cpu, expected;
    for (unsigned i = 0; i < sizeof cpu; ++i) ((u8 *)&cpu)[i] = (u8)(i * 13 + 19);
    cpu.r[4] = (u64)stack;
    memcpy(&expected, &cpu, sizeof cpu);
    if (argc > 2) {
        expected.r[3] = stack[0];       /* pop rbx */
        expected.r[0] = expected.r[1];  /* mov rax, rcx */
        expected.r[4] += 16;           /* pop + ret */
        f_1080(&cpu);
    } else {
        expected.r[0] = expected.r[1] = data;
        expected.r[4] += 8;            /* ret */
        f_1000(&cpu);
    }
    return memcmp(&cpu, &expected, sizeof cpu) != 0;
}
"#;

#[test]
fn tail_abi_spill_preserves_the_whole_cpu_on_arm64() {
    const FLAGS: &[&str] = &["-mcpu=apple-m1", "-mllvm", "-disable-machine-sink", "-mllvm",
        "-enable-misched=false", "-DRT_TSO", "-DRT_NEON_HELPERS", "-w"];
    let dir = workdir("tail_abi_spill_cpu");
    for slot in [SLOT, SLOT + 1] {
        fs::write(dir.join("input.exe"), normal_pe(slot)).unwrap();
        for split in [None, Some("20")] {
            for value in ["0", "1"] {
                lift(&dir, "cpu", Some(value), split, &[], &[]);
                let build_dir = dir.join(format!("cpu-build-{}", split.unwrap_or("mono")));
                fs::create_dir_all(&build_dir).unwrap();
                fs::write(build_dir.join("driver.c"), DRIVER).unwrap();
                let files = if split.is_some() {
                    for name in ["table.c", "tu_00000.c"] {
                        fs::copy(dir.join("cpu-20").join(name), build_dir.join(name)).unwrap();
                    }
                    &["driver.c", "table.c", "tu_00000.c"][..]
                } else {
                    fs::copy(dir.join("cpu-mono"), build_dir.join("unit.c")).unwrap();
                    &["driver.c", "unit.c"][..]
                };
                compile_arm_only(&build_dir, files, FLAGS);
                let exe = build_dir.join("drv_arm");
                let slot_arg = format!("{slot:#x}");
                run(Command::new(&exe).arg(&slot_arg));
                run(Command::new(&exe).args([&slot_arg, "pop"]));

                let asm = run(Command::new("otool").arg("-tv").arg(&exe));
                let source = asm.split_once("\n_f_1000:\n").unwrap().1.lines()
                    .take_while(|line| !line.ends_with(':')).filter_map(|line| line.split_whitespace().nth(1))
                    .collect::<Vec<_>>();
                assert!(source.iter().any(|op| matches!(*op, "ldapr" | "ldar")) && source.contains(&"dmb"));
                eprintln!("slot={slot:#x} split={split:?} option={value}: {} instructions, {} loads, {} stores in f_1000",
                    source.len(), source.iter().filter(|op| op.starts_with("ld")).count(),
                    source.iter().filter(|op| op.starts_with("st")).count());

                if value == "1" && slot == SLOT && split.is_none() {
                    // Negative control: forcing the optimization after pop rbx drops the popped value.
                    let unit = build_dir.join("unit.c");
                    let c = fs::read_to_string(&unit).unwrap();
                    assert_eq!(c.matches(FULL_TAIL).count(), 1);
                    fs::write(unit, c.replace(FULL_TAIL, NARROW_TAIL)).unwrap();
                    compile_arm_only(&build_dir, files, FLAGS);
                    assert_eq!(Command::new(&exe).args([&slot_arg, "pop"]).status().unwrap().code(), Some(1));
                }
            }
        }
    }
}

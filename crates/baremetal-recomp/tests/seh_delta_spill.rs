#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

use std::process::Command;

use baremetal_recomp::lift::{Ctx, FuncIn, lift_function, table_unit};
use common::*;
use iced_x86::{Decoder, DecoderOptions};

const BASE: u64 = 0x140000000;
const ENTRY: u64 = BASE + 0x100;
const A: u64 = ENTRY + 9;
const B: u64 = A + 8;
const CODE: &[u8] = &[
    0x48, 0x83, 0xec, 0x08, // sub rsp, 8
    0x48, 0x85, 0xc9, // test rcx, rcx
    0x75, 0x08, // jnz B
    0x48, 0x8b, 0x84, 0x24, 0x00, 0x00, 0xff, 0xff, // A: mov rax, [rsp-65536]
    0x48, 0x8b, 0x94, 0x24, 0x00, 0x80, 0xff, 0xff, // B: mov rdx, [rsp-32768]
    0x4d, 0x8b, 0x10, // mov r10, [r8] (shared acquire in the loop headed by B)
    0x49, 0x83, 0xc3, 0x01, // add r11, 1 (not a polling loop)
    0xf6, 0xc1, 0x02, // test cl, 2
    0x75, 0xec, // jnz B
    0x48, 0x83, 0xc4, 0x08, // pad: add rsp, 8
    0xc3, // ret
];

// Each lift runs in a child test process: switch values never mutate the test runner's environment.
#[test]
fn emit_seh_body() {
    let Some(path) = std::env::var_os("RECOMP_SEH_TEST_OUTPUT") else {
        return;
    };
    let ins: Vec<_> = Decoder::with_ip(64, CODE, ENTRY, DecoderOptions::NONE)
        .iter()
        .collect();
    assert!(ins.iter().all(|i| !i.is_invalid()));
    assert_eq!(ins[2].near_branch_target(), B);
    assert_eq!(ins[8].near_branch_target(), B);
    let end = ENTRY + CODE.len() as u64;
    let f = FuncIn {
        begin_va: ENTRY,
        end_va: end,
        ins: &ins,
        tables: Default::default(),
        extra: vec![],
        landing_pads: vec![end - 5],
        entries: vec![],
    };
    let ctx = Ctx {
        image_base: BASE,
        is_func: &|va| va == ENTRY,
        saved_reads: None,
    };
    let mut c = table_unit(BASE, &[ENTRY], &[(ENTRY, end - 5)]);
    c.push_str(&lift_function(&ctx, &f).unwrap());
    std::fs::write(path, c).unwrap();
}

fn emit(path: &std::path::Path, value: Option<&str>, tso: &str) -> String {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "emit_seh_body"])
        .env("RECOMP_SEH_TEST_OUTPUT", path)
        .env("BAREMETAL_LIFT_TSO", tso)
        .env_remove("BAREMETAL_LIFT_WRITE_SPILL")
        .env_remove("BAREMETAL_LIFT_SEH_DELTA_SPILL");
    if let Some(value) = value {
        cmd.env("BAREMETAL_LIFT_SEH_DELTA_SPILL", value);
    }
    run(&mut cmd);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn disabled_matches_the_pre_change_c() {
    let path = workdir("seh_delta_spill_off").join("unit.c");
    // Captured at 543101de with emit_seh_body, before modifying the lifter.
    let before = include_str!("fixtures/seh_delta_spill_before.c");
    for value in [None, Some("0"), Some("on")] {
        assert_eq!(emit(&path, value, "default"), before);
    }
}

#[test]
fn faults_and_resumes_with_the_full_guest_context() {
    for (tso, define) in [
        ("default", "-DRT_TSO"),
        ("strict", "-DRT_TSO_ALL"),
        ("relaxed", "-DRT_TSO"),
    ] {
        let dir = workdir(&format!("seh_delta_spill_{tso}"));
        let path = dir.join("unit.c");
        let c = emit(&path, Some("1"), tso);
        assert!(
            c.contains(&format!("L_{B:x}:;\nSPILL();\nmark_{B:x}: c->rip = ")),
            "{c}"
        );
        assert_eq!(c.matches(&format!("goto mark_{B:x};")).count(), 1, "{c}");
        assert!(c.contains(&format!("case {B:#x}ull: goto L_{B:x};")), "{c}");
        assert_eq!(c.matches(&format!("goto L_{B:x};")).count(), 3, "{c}");
        let a_to_b = c.split_once(&format!("L_{A:x}:;")).unwrap().1;
        let a_to_b = a_to_b.split_once(&format!("L_{B:x}:;")).unwrap().0;
        assert_eq!(a_to_b.contains("RT_FENCE_LD();"), tso == "relaxed", "{c}");
        if tso == "relaxed" {
            assert!(a_to_b.contains("RT_FENCE_LD();c->r[0]"), "{c}");
        }
        let driver = repo_root().join("crates/baremetal-recomp/tests/fixtures/seh_delta_spill.c");
        compile_arm(
            &dir,
            &driver,
            &path,
            &[
                define,
                "-mcpu=apple-m1",
                "-mllvm",
                "-disable-machine-sink",
                "-mllvm",
                "-enable-misched=false",
            ],
        );
        for scenario in ["0", "1", "2"] {
            run(Command::new(dir.join("drv_arm")).arg(scenario));
        }
    }
}

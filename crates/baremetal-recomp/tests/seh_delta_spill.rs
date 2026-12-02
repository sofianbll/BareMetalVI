#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

use std::fs::{self, File};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use baremetal_recomp::lift::{Ctx, FuncIn, lift_function, table_unit};
use common::{repo_root, workdir, write_runtime};
use iced_x86::{Decoder, DecoderOptions};

const BASE: u64 = 0x140000000;
const ENTRY: u64 = BASE + 0x100;
const A: u64 = ENTRY + 9;
const B: u64 = A + 8;
const DRIVER_TIMEOUT: Duration = Duration::from_secs(5);
const TOOL_TIMEOUT: Duration = Duration::from_secs(60);
const SIGKILL: i32 = 9;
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
    fs::write(path, c).unwrap();
}

#[derive(Debug)]
enum Completion {
    Exited(ExitStatus),
    TimedOut(ExitStatus),
}

fn run_bounded(cmd: &mut Command, log: &Path, timeout: Duration) -> Completion {
    // Files, not pipes: neither a full buffer nor a descendant holding it open can stall the watchdog.
    let output = File::create(log).unwrap();
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {cmd:?}: {e}"));
    let start = Instant::now();
    let timed_out = loop {
        match child.try_wait() {
            Ok(Some(_)) => break Ok(false),
            Ok(None) => {
                let remaining = timeout.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    break Ok(true);
                }
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
            Err(e) => break Err(e),
        }
    };
    let kill = if matches!(timed_out, Ok(false)) {
        Ok(())
    } else {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        // SAFETY: this command has its own process group, still owned by the unreaped child.
        // Signal the group so a timed-out clang cannot leave its linker running.
        if unsafe { kill(-(child.id() as i32), SIGKILL) } == 0 {
            Ok(())
        } else {
            child.kill()
        }
    };
    let waited = child.wait();
    let timed_out = timed_out.unwrap_or_else(|e| panic!("poll {cmd:?}: {e}"));
    kill.unwrap_or_else(|e| panic!("kill {cmd:?}: {e}"));
    let status = waited.unwrap_or_else(|e| panic!("wait {cmd:?}: {e}"));
    if timed_out {
        Completion::TimedOut(status)
    } else {
        Completion::Exited(status)
    }
}

#[test]
fn watchdog_kills_and_reaps_a_stalled_child() {
    let log = workdir("seh_delta_spill_watchdog").join("child.log");
    let completion = run_bounded(
        Command::new("/bin/sleep").arg("60"),
        &log,
        Duration::from_millis(100),
    );
    assert!(
        matches!(completion, Completion::TimedOut(status) if status.signal() == Some(SIGKILL)),
        "{completion:?}"
    );
}

fn checked(cmd: &mut Command, dir: &Path, timeout: Duration) -> Result<String, String> {
    let log = dir.join("child.log");
    let completion = run_bounded(cmd, &log, timeout);
    let output = fs::read(&log).unwrap();
    let output = String::from_utf8_lossy(&output);
    match completion {
        Completion::Exited(status) if status.success() => {}
        Completion::Exited(status) => return Err(format!("{cmd:?} failed ({status}):\n{output}")),
        Completion::TimedOut(status) => {
            return Err(format!(
                "{cmd:?} timed out after {timeout:?} ({status}):\n{output}"
            ));
        }
    }
    if output.contains("BAREMETAL_LIFT_WRITE_SPILL=check:") {
        return Err(format!("{cmd:?}:\n{output}"));
    }
    Ok(output.into_owned())
}

fn emit(path: &Path, value: Option<&str>, tso: &str) -> String {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "emit_seh_body"])
        .env("RECOMP_SEH_TEST_OUTPUT", path)
        .env("BAREMETAL_LIFT_TSO", tso)
        .env_remove("BAREMETAL_LIFT_FUSE_CMP_JL")
        .env_remove("BAREMETAL_LIFT_TAIL_ABI_SPILL")
        .env_remove("BAREMETAL_LIFT_WRITE_SPILL")
        .env_remove("BAREMETAL_LIFT_SEH_DELTA_SPILL");
    if let Some(value) = value {
        cmd.env("BAREMETAL_LIFT_SEH_DELTA_SPILL", value);
    }
    checked(&mut cmd, path.parent().unwrap(), TOOL_TIMEOUT).unwrap_or_else(|e| panic!("{e}"));
    fs::read_to_string(path).unwrap()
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
    const SCENARIOS: &[&str] = &[
        "fault-a",
        "fault-b",
        "direct-b",
        "fault-a-then-b",
        "back-edge",
        "sequence",
    ];
    for (tso, define) in [
        ("default", "-DRT_TSO"),
        ("strict", "-DRT_TSO_ALL"),
        ("relaxed", "-DRT_TSO"),
    ] {
        let driver = repo_root().join("crates/baremetal-recomp/tests/fixtures/seh_delta_spill.c");
        let variants = ["0", "1"].map(|value| {
            let dir = workdir(&format!("seh_delta_spill_{tso}_{value}"));
            let path = dir.join("unit.c");
            let c = emit(&path, Some(value), tso);
            if value == "1" {
                assert_delta_spill(&c, tso);
            }
            write_runtime(&dir);
            let binary = dir.join("drv_arm");
            checked(
                Command::new("clang")
                    .args([
                        "-arch",
                        "arm64",
                        "-O2",
                        "-ffp-contract=off",
                        "-Wno-unused",
                        "-DLIFTED",
                    ])
                    .args([
                        define,
                        "-mcpu=apple-m1",
                        "-mllvm",
                        "-disable-machine-sink",
                        "-mllvm",
                        "-enable-misched=false",
                    ])
                    .arg("-I")
                    .arg(&dir)
                    .args([&driver, &path, &dir.join("rt_host.c")])
                    .arg("-o")
                    .arg(&binary),
                &dir,
                TOOL_TIMEOUT,
            )
            .unwrap_or_else(|e| panic!("{e}"));
            (dir, binary)
        });
        for scenario in SCENARIOS {
            let [reference, optimized] = variants.each_ref().map(|(dir, binary)| {
                checked(Command::new(binary).arg(scenario), dir, DRIVER_TIMEOUT)
            });
            match (reference, optimized) {
                (Ok(reference), Ok(optimized)) => {
                    assert_eq!(reference, optimized, "TSO={tso}, scenario={scenario}");
                }
                (reference, optimized) => {
                    panic!(
                        "TSO={tso}, scenario={scenario}\noption off: {reference:?}\noption on: {optimized:?}"
                    );
                }
            }
        }
    }
}

fn assert_delta_spill(c: &str, tso: &str) {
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
}

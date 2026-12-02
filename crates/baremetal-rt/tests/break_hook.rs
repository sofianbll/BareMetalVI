//! The runtime built from this tree takes the host's hook for the title's `int3` (`rt_break_install`, #28).
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

unsafe extern "C" fn never(_: u64) -> i32 {
    0
}

#[test]
fn a_current_runtime_takes_the_break_hook() {
    baremetal_rt::open(&common::runtime_dylib()).expect("open");
    assert!(baremetal_rt::install_break_hook(never));
}

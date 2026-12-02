//! A runtime lifted before `rt_break_install` existed still opens: the title runs as it did, and the host is told
//! the hook could not be installed (#28). The old runtime is today's with that one symbol renamed away.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

unsafe extern "C" fn never(_: u64) -> i32 {
    0
}

#[test]
fn a_runtime_without_the_break_hook_opens_and_says_so() {
    let old = common::runtime_dylib_with(&["-Drt_break_install=rt_break_install_renamed"]);
    baremetal_rt::open(&old).expect("an old runtime still opens");
    assert!(!baremetal_rt::install_break_hook(never));
}

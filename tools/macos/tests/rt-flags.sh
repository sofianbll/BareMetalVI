#!/bin/bash
# Run: /bin/bash tools/macos/tests/rt-flags.sh  (RT_SRC=<dir> tries another copy of the runtime headers)
set -eu
[ "$(uname -m)" = arm64 ] || { echo "rt-flags: arm64 only, skipped"; exit 0; }
tests=$(cd "$(dirname "$0")" && pwd)
src=${RT_SRC:-$tests/../../../crates/baremetal-recomp/src}
work=$(mktemp -d "${TMPDIR:-/tmp}/rt-flags.XXXXXX")
trap 'rm -rf "$work"' EXIT

# Use the embedded header and the default lift's clang options.
cat "$src/rt.h" "$src/rt_vec.h" > "$work/rt.h"
xcrun clang -arch arm64 -O2 -ffp-contract=off -mcpu=apple-m1 -mllvm -disable-machine-sink \
  -mllvm -enable-misched=false -DRT_TSO -DRT_NEON_HELPERS -I "$work" "$tests/rt-flags.c" -o "$work/probe"
"$work/probe"

#!/bin/bash
# A guest int3 in lifted code (#28): what the runtime does with it, without the game. Builds the real
# rt_host.c and rt.h with a hand-written unit (crates/baremetal-recomp/tests/fixtures/brkprobe.c).
# Run: /bin/bash tools/macos/tests/rt-break.sh   (RT_SRC=<dir> tries another copy of crates/baremetal-recomp/src)
set -eu
[ "$(uname -m)" = arm64 ] || { echo "rt-break: arm64 only, skipped"; exit 0; }
root=$(cd "$(dirname "$0")/../../.." && pwd)
src=${RT_SRC:-$root/crates/baremetal-recomp/src}
work=$(mktemp -d "${TMPDIR:-/tmp}/rt break.XXXXXX")
trap 'rm -rf "$work"' EXIT
fail() { echo "FAIL: $*"; sed 's/^/  | /' "$work/err" 2>/dev/null || true; exit 1; }

# The runtime's header is rt.h and rt_vec.h as one file (lift.rs RT_HEADER).
cat "$src/rt.h" "$src/rt_vec.h" > "$work/rt.h"
clang -arch arm64 -O2 -w -I "$work" "$root/crates/baremetal-recomp/tests/fixtures/brkprobe.c" "$src/rt_host.c" -o "$work/probe" ||
  fail "build"
run() { status=0; { "$work/probe" "$@" 2> "$work/err"; } 2> /dev/null || status=$?; }

# Nothing asked to go on: the title's int3 ends the process (SIGABRT) and says where.
run trap
[ "$status" -eq 134 ] || fail "trap: exit $status, expected 134 (SIGABRT)"
grep -q 'rt_trap: guest site image+0x1001' "$work/err" || fail "trap: the abort does not name the site"
echo "rt-break ok"

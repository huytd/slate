#!/usr/bin/env bash
# The "everything still works" gate, run before and after every change:
#   1. release build, with compiler warnings counted
#   2. unit tests, REPEAT times (default 3) to catch flaky ones
#   3. GUI smoke test of the main user flows (screenshots + video)
#
#   scripts/dev/check.sh [--repeat N] [--no-smoke] [--out DIR]
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
cd "$ROOT"
source "$HERE/env.sh"
REPEAT=3; SMOKE=1; OUT=target/smoke/check
while [ $# -gt 0 ]; do
  case $1 in --repeat) REPEAT=$2; shift ;; --no-smoke) SMOKE=0 ;; --out) OUT=$2; shift ;; *) echo "unknown arg $1" >&2; exit 2 ;; esac
  shift
done
status=0
step() { printf '\n\033[1;34m== %s\033[0m\n' "$*"; }

step "build (release)"
if cargo build --release 2>&1 | tee target/build.log | grep -E '^(warning|error)' | sort | uniq -c; then :; fi
grep -q '^error' target/build.log && { echo "build failed"; exit 1; }
echo "warnings: $(grep -c '^warning' target/build.log || true)"

step "unit tests x$REPEAT"
for i in $(seq "$REPEAT"); do
  res=$(cargo test --quiet 2>&1 | grep -E '^test result|panicked|FAILED' )
  echo "run $i: $(echo "$res" | grep '^test result' | head -1)"
  echo "$res" | grep -qE 'FAILED|panicked' && { echo "$res"; status=1; }
done

step "harness tests"
python3 "$HERE/test_perf_compare.py" 2>&1 | tail -1 | grep -q '^OK' && echo "perf-compare: ok" || { echo "perf-compare tests failed"; status=1; }

if [ $SMOKE = 1 ]; then
  step "GUI smoke test"
  "$HERE/smoke.sh" --bin target/release/slate --out "$OUT" || status=1
fi

step "result"
[ $status = 0 ] && echo "ALL CHECKS PASSED" || echo "CHECKS FAILED"
exit $status

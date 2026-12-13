#!/usr/bin/env bash
# A/B performance comparison that survives a noisy machine: builds BASE_REV
# and the working tree, then runs their benchmarks and app metrics
# *interleaved* (base, new, new, base, ...) for K rounds, so drift in machine
# speed lands on both sides equally.
#
#   scripts/dev/perf-ab.sh BASE_REV [--rounds K] [--no-gui] [--label NAME]
#
# Writes target/perf/NAME.json (default ab-<base>-vs-<head>) holding every
# run's median per side, and prints the comparison table
# (scripts/dev/perf-compare.py target/perf/NAME.json). An A/A run
# (BASE_REV = HEAD on a clean tree) should report no changes.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
cd "$ROOT"
source "$HERE/env.sh"

BASE=; ROUNDS=5; GUI=1; LABEL=
while [ $# -gt 0 ]; do
  case $1 in
    --rounds) ROUNDS=$2; shift ;;
    --no-gui) GUI=0 ;;
    --label) LABEL=$2; shift ;;
    -*) echo "unknown arg $1" >&2; exit 2 ;;
    *) BASE=$1 ;;
  esac
  shift
done
[ -n "$BASE" ] || { echo "usage: perf-ab.sh BASE_REV [--rounds K] [--no-gui] [--label NAME]" >&2; exit 2; }
BASE_SHA=$(git rev-parse --verify "$BASE^{commit}")
HEAD_DESC=$(git rev-parse --short HEAD)$(git diff --quiet HEAD || echo -dirty)
[ -n "$LABEL" ] || LABEL="ab-$(git rev-parse --short "$BASE_SHA")-vs-$HEAD_DESC"

AB=$ROOT/target/ab
SRC_BASE=$AB/src-base
# One target dir per side. A shared one is not safe: cargo judges freshness by
# mtime, and the base worktree's files are newer than the working tree's, so
# the second build can reuse the first one's binaries (round 5 lost an A/B to this).
mkdir -p "$AB" target/perf
CORPUS=$("$HERE/corpus.sh")

# build SIDE MANIFEST: copies the app and benchmark binaries to $AB/SIDE-{app,bench}
build() {
  local side=$1 manifest=$2 bench
  echo "[ab] building $side" >&2
  export CARGO_TARGET_DIR=$AB/cargo-$side
  cargo build --release --quiet --manifest-path "$manifest"
  cp "$CARGO_TARGET_DIR/release/slate" "$AB/$side-app"
  bench=$(cargo test --release --no-run --bin slate --manifest-path "$manifest" --message-format=json 2>/dev/null \
    | python3 -c 'import json,sys
for l in sys.stdin:
    m = json.loads(l)
    if m.get("reason") == "compiler-artifact" and m.get("profile", {}).get("test") and m.get("executable"):
        print(m["executable"])' | tail -1)
  cp "$bench" "$AB/$side-bench"
}

git worktree remove --force "$SRC_BASE" 2>/dev/null || rm -rf "$SRC_BASE"
git worktree prune
git worktree add --quiet --detach "$SRC_BASE" "$BASE_SHA"
trap 'git -C "$ROOT" worktree remove --force "$SRC_BASE" 2>/dev/null || true' EXIT
build base "$SRC_BASE/Cargo.toml"
build new "$ROOT/Cargo.toml"
# Different sources must give different binaries, or the comparison is void.
if ! git diff --quiet "$BASE_SHA" -- src Cargo.toml Cargo.lock build.rs vendor \
   && cmp -s "$AB/base-bench" "$AB/new-bench"; then
  echo "[ab] base and new sources differ but built identical binaries; aborting" >&2
  exit 1
fi

RAW=$AB/$LABEL.raw
: > "$RAW"
# run SIDE ROUND: one benchmark pass (+ one app-metrics launch) tagged with side and round
run() {
  local side=$1 r=$2
  echo "[ab] round $r: $side" >&2
  SLATE_PERF_CORPUS=$CORPUS "$AB/$side-bench" perf_ --ignored --nocapture --test-threads=1 2>/dev/null \
    | grep -o 'PERF {.*}' | sed "s/^PERF /$side $r /" >> "$RAW"
  if [ $GUI = 1 ]; then
    "$HERE/gui-metrics.sh" --bin "$AB/$side-app" --runs 1 2>/dev/null \
      | grep -o 'PERF {.*}' | sed "s/^PERF /$side $r /" >> "$RAW"
  fi
}
for r in $(seq "$ROUNDS"); do
  if [ $((r % 2)) = 1 ]; then run base "$r"; run new "$r"; else run new "$r"; run base "$r"; fi
done

python3 - "$RAW" "target/perf/$LABEL.json" "$LABEL" "$BASE_SHA" <<'PY'
import json, subprocess, sys, datetime, os, platform
raw, out, label, base_sha = sys.argv[1:5]
sides = {"base": {}, "new": {}}
for line in open(raw):
    side, _round, js = line.split(" ", 2)
    m = json.loads(js)
    e = sides[side].setdefault(m["name"], {"unit": m["unit"], "runs": []})
    e["runs"].append(m["median"])
git = lambda *a: subprocess.run(["git", *a], capture_output=True, text=True).stdout.strip()
meta = {
    "label": label, "kind": "ab",
    "base": base_sha, "head": git("rev-parse", "HEAD"), "dirty": bool(git("status", "--porcelain")),
    "date": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
    "cpu": next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), platform.processor()),
    "cores": os.cpu_count(),
}
json.dump({"meta": meta, "base": sides["base"], "new": sides["new"]}, open(out, "w"), indent=1)
print(f"[ab] wrote {out}", file=sys.stderr)
PY
python3 "$HERE/perf-compare.py" "target/perf/$LABEL.json"

#!/usr/bin/env bash
# Record performance metrics for the current working tree.
#
#   scripts/dev/perf.sh [LABEL] [--no-gui] [--runs N]
#
# Writes target/perf/LABEL.json (LABEL defaults to the short commit hash, with
# "-dirty" when the tree has changes). Compare two runs with:
#   scripts/dev/perf-compare.py target/perf/BASE.json target/perf/NEW.json
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
cd "$ROOT"
source "$HERE/env.sh"

LABEL=; GUI=1; RUNS=3
while [ $# -gt 0 ]; do
  case $1 in
    --no-gui) GUI=0 ;;
    --runs) RUNS=$2; shift ;;
    -*) echo "unknown arg $1" >&2; exit 2 ;;
    *) LABEL=$1 ;;
  esac
  shift
done
[ -n "$LABEL" ] || LABEL=$(git rev-parse --short HEAD)$(git diff --quiet HEAD || echo -dirty)
mkdir -p target/perf
RAW=target/perf/$LABEL.raw
: > "$RAW"

CORPUS=$("$HERE/corpus.sh")
echo "[perf] corpus: $CORPUS" >&2
echo "[perf] building release binary and benchmarks" >&2
cargo build --release --quiet
SLATE_PERF_CORPUS=$CORPUS cargo test --release --quiet --bin slate perf_ -- --ignored --nocapture --test-threads=1 \
  | tee /dev/stderr | grep -o 'PERF {.*}' >> "$RAW"
if [ $GUI = 1 ]; then
  echo "[perf] app-level metrics ($RUNS launches)" >&2
  "$HERE/gui-metrics.sh" --bin target/release/slate --runs "$RUNS" | tee /dev/stderr | grep -o 'PERF {.*}' >> "$RAW"
fi

python3 - "$RAW" "target/perf/$LABEL.json" "$LABEL" <<'PY'
import json, platform, subprocess, sys, datetime, os
raw, out, label = sys.argv[1:4]
metrics = {}
for line in open(raw):
    m = json.loads(line[len("PERF "):])
    metrics[m.pop("name")] = m
git = lambda *a: subprocess.run(["git", *a], capture_output=True, text=True).stdout.strip()
meta = {
    "label": label,
    "commit": git("rev-parse", "HEAD"),
    "dirty": bool(git("status", "--porcelain")),
    "date": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
    "cpu": next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), platform.processor()),
    "cores": os.cpu_count(),
    "rustc": subprocess.run(["rustc", "--version"], capture_output=True, text=True).stdout.strip(),
}
json.dump({"meta": meta, "metrics": metrics}, open(out, "w"), indent=1)
print(f"[perf] wrote {out} ({len(metrics)} metrics)", file=sys.stderr)
PY
rm -f "$RAW"

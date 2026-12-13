#!/usr/bin/env bash
# App-level metrics from the real binary under Xvfb. Prints PERF lines in the
# same format as src/perf.rs:
#   app.startup_to_window      exec -> window mapped (ms)
#   app.rss_after_open         resident memory once the workspace is indexed (MB)
#   app.idle_cpu               CPU use while idle on the welcome page after indexing (%)
#   app.keystroke_cpu.small    CPU per typed key, ~800-line file (ms/key)
#   app.keystroke_cpu.huge     CPU per typed key, 125k-line file (ms/key)
# CPU numbers include software rendering (lavapipe), so they overstate real
# hardware costs, but they move with the app's own per-frame work.
#
#   scripts/dev/gui-metrics.sh [--bin target/release/slate] [--runs 3]
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
source "$HERE/lib-gui.sh"
BIN=$ROOT/target/release/slate
RUNS=3
while [ $# -gt 0 ]; do
  case $1 in --bin) BIN=$2; shift ;; --runs) RUNS=$2; shift ;; *) echo "unknown arg $1" >&2; exit 2 ;; esac
  shift
done
ensure_xvfb
WORK=$(mktemp -d)
trap 'stop_slate; rm -rf "$WORK"' EXIT
FX=$WORK/ws
make_fixture "$FX"
CORPUS=$("$HERE/corpus.sh")
python3 -c "import sys; open(sys.argv[2],'w').write(open(sys.argv[1]).read()*10)" \
  "$CORPUS/gpui-0.3.0/src/window.rs" "$FX/huge.rs"

emit() { # name unit values...
  local name=$1 unit=$2; shift 2
  python3 - "$name" "$unit" "$@" <<'PY'
import sys
name, unit, vals = sys.argv[1], sys.argv[2], sorted(float(v) for v in sys.argv[3:])
print(f'PERF {{"name":"{name}","median":{vals[len(vals)//2]:.4f},"min":{vals[0]:.4f},"unit":"{unit}","iters":{len(vals)}}}')
PY
}

# type_cost FILE_QUERY LINE: open a file via Ctrl+P, go to LINE, type a line;
# prints CPU ms per key.
type_cost() {
  xdotool key ctrl+p; sleep 1; xdotool type --delay 30 "$1"; sleep 1; xdotool key Return; sleep 3
  xdotool key ctrl+g; sleep 0.5; xdotool type "$2"; xdotool key Return; sleep 2
  local c0 c1 keys="let typed_by_metrics = 42; // 0123456789"
  c0=$(cpu_ms "$SLATE_PID")
  xdotool type --delay 50 "$keys"
  sleep 1
  c1=$(cpu_ms "$SLATE_PID")
  awk -v a="$c0" -v b="$c1" -v n="${#keys}" 'BEGIN { printf "%.3f", (b - a) / n }'
}

startup=(); rss=(); idle=(); small=(); huge=()
for i in $(seq "$RUNS"); do
  git -C "$FX" checkout -q -- . 2>/dev/null
  launch_slate "$BIN" "$FX" "$WORK/app.log" || exit 1
  startup+=("$STARTUP_MS")
  sleep 4  # workspace index + first paints
  rss+=("$(rss_mb "$SLATE_PID")")
  c0=$(cpu_ms "$SLATE_PID"); sleep 5; c1=$(cpu_ms "$SLATE_PID")
  idle+=("$(awk -v a="$c0" -v b="$c1" 'BEGIN { printf "%.2f", (b - a) / 50 }')")
  small+=("$(type_cost sessions.py 400)")
  huge+=("$(type_cost huge.rs 60000)")
  alive || { echo "app died during run $i" >&2; cat "$WORK/app.log" >&2; exit 1; }
  stop_slate
done
emit app.startup_to_window ms "${startup[@]}"
emit app.rss_after_open MB "${rss[@]}"
emit app.idle_cpu pct "${idle[@]}"
emit app.keystroke_cpu.small ms "${small[@]}"
emit app.keystroke_cpu.huge ms "${huge[@]}"

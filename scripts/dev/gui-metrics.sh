#!/usr/bin/env bash
# App-level metrics from the real binary under Xvfb. Prints PERF lines in the
# same format as src/perf.rs:
#   app.startup_to_window      exec -> window mapped (ms)
#   app.rss_after_open         resident memory once the workspace is indexed (MB)
#   app.idle_cpu               CPU use while idle on the welcome page after indexing (%)
#   app.idle_renders           app re-renders in 5 s idle on the welcome page
#   app.idle_frames.editor     editor frames in 5 s idle with a small file open
#   app.key_latency.small      key press -> pixels on screen, ~800-line file (ms)
#   app.key_latency.huge       key press -> pixels on screen, 125k-line file (ms)
#   app.find_latency.huge      the same with the find bar open (a query with no
#                              matches: every edit searches the whole file again)
#   app.settle_frames.big      editor frames in the 5 s after typing a line
#                              (1 s grace) mid-way through a 12k-line file
#                              whose highlighting had finished
#   app.settle_cpu.big         CPU use over those 5 s (%)
# Rendering is software Vulkan (lavapipe), so absolute numbers overstate real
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
cp "$CORPUS/gpui-0.3.0/src/window.rs" "$FX/big.rs"

emit() { # name unit values...
  local name=$1 unit=$2; shift 2
  python3 - "$name" "$unit" "$@" <<'PY'
import sys
name, unit, vals = sys.argv[1], sys.argv[2], sorted(float(v) for v in sys.argv[3:])
print(f'PERF {{"name":"{name}","median":{vals[len(vals)//2]:.4f},"min":{vals[0]:.4f},"unit":"{unit}","iters":{len(vals)}}}')
PY
}

PY=${SLATE_DEV_CACHE:-$HOME/.cache/slate-dev}/py/bin/python

# key_latency FILE_QUERY LINE: open a file via Ctrl+P, go to LINE, then time
# isolated key presses until they show up on screen; prints the median (ms).
key_latency() {
  xdotool key ctrl+p; sleep 1; xdotool type --delay 30 "$1"; sleep 1; xdotool key Return; sleep 3
  xdotool key ctrl+g; sleep 0.5; xdotool type "$2"; xdotool key Return; sleep 2
  "$PY" "$HERE/keylatency.py" "$SLATE_WIN" --keys 12 --gap 0.6 | awk '/^median/ { print $2 }'
}

# count_since LOG START_LINE PATTERN: matching lines appended after START_LINE
count_since() { tail -n +"$(( $2 + 1 ))" "$1" | grep -c "$3" || true; }
export RUST_LOG=${RUST_LOG:-warn,slate::frame=debug}  # render/frame trace for the idle counts

startup=(); rss=(); idle=(); renders=(); edframes=(); small=(); huge=(); find=(); settle_frames=(); settle_cpu=()
for i in $(seq "$RUNS"); do
  git -C "$FX" checkout -q -- . 2>/dev/null
  launch_slate "$BIN" "$FX" "$WORK/app.log" || exit 1
  startup+=("$STARTUP_MS")
  sleep 4  # workspace index + first paints
  rss+=("$(rss_mb "$SLATE_PID")")
  n0=$(wc -l <"$WORK/app.log")
  c0=$(cpu_ms "$SLATE_PID"); sleep 5; c1=$(cpu_ms "$SLATE_PID")
  idle+=("$(awk -v a="$c0" -v b="$c1" 'BEGIN { printf "%.2f", (b - a) / 50 }')")
  renders+=("$(count_since "$WORK/app.log" "$n0" "app render")")
  small+=("$(key_latency sessions.py 400)")
  sleep 3; n0=$(wc -l <"$WORK/app.log"); sleep 5
  edframes+=("$(count_since "$WORK/app.log" "$n0" "editor prepaint")")
  # Settle: open the 12k-line file mid-way, let its first highlight finish
  # (~8 s at one 4 ms slice per frame), type a line, then watch.
  xdotool key ctrl+p; sleep 1; xdotool type --delay 30 big.rs; sleep 1; xdotool key Return; sleep 1
  xdotool key ctrl+g; sleep 0.5; xdotool type 6000; xdotool key Return; sleep 14
  xdotool type --delay 80 "let x = 1;"; sleep 1; n0=$(wc -l <"$WORK/app.log")
  c0=$(cpu_ms "$SLATE_PID"); sleep 5; c1=$(cpu_ms "$SLATE_PID")
  settle_frames+=("$(count_since "$WORK/app.log" "$n0" "editor prepaint")")
  settle_cpu+=("$(awk -v a="$c0" -v b="$c1" 'BEGIN { printf "%.2f", (b - a) / 50 }')")
  huge+=("$(key_latency huge.rs 60000)")
  xdotool key ctrl+f; sleep 1; xdotool type --delay 50 zq_not_here; sleep 1
  xdotool mousemove --window "$SLATE_WIN" 500 500 click 1; sleep 1  # back into the text
  find+=("$("$PY" "$HERE/keylatency.py" "$SLATE_WIN" --keys 12 --gap 0.6 | awk '/^median/ { print $2 }')")
  xdotool key Escape
  alive || { echo "app died during run $i" >&2; cat "$WORK/app.log" >&2; exit 1; }
  stop_slate
done
emit app.startup_to_window ms "${startup[@]}"
emit app.rss_after_open MB "${rss[@]}"
emit app.idle_cpu pct "${idle[@]}"
emit app.idle_renders renders "${renders[@]}"
emit app.idle_frames.editor frames "${edframes[@]}"
emit app.key_latency.small ms "${small[@]}"
emit app.key_latency.huge ms "${huge[@]}"
emit app.find_latency.huge ms "${find[@]}"
emit app.settle_frames.big frames "${settle_frames[@]}"
emit app.settle_cpu.big pct "${settle_cpu[@]}"

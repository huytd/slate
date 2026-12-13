#!/usr/bin/env bash
# settle-trace.sh BIN OUT_PREFIX: open the 12k-line file mid-way, wait for its
# first highlight, type a line, and log editor frame times + CPU samples.
# Writes OUT_PREFIX.frames (ms since typing started, one per frame),
# OUT_PREFIX.cpu (t_ms cpu_ms) and OUT_PREFIX.png (screenshot 3 s after typing).
set -euo pipefail
SLATE=/home/user/slate
source "$SLATE/scripts/dev/lib-gui.sh"
BIN=$1; OUT=$2
ensure_xvfb
WORK=$(mktemp -d)
trap 'stop_slate; rm -rf "$WORK"' EXIT
make_fixture "$WORK/ws"
CORPUS=$("$SLATE/scripts/dev/corpus.sh")
cp "$CORPUS/gpui-0.3.0/src/window.rs" "$WORK/ws/big.rs"
export RUST_LOG=warn,slate::frame=debug
launch_slate "$BIN" "$WORK/ws" "$WORK/app.log"
sleep 3
xdotool key ctrl+p; sleep 1; xdotool type --delay 30 big.rs; sleep 1; xdotool key Return; sleep 1
xdotool key ctrl+g; sleep 0.5; xdotool type 6000; xdotool key Return; sleep 14
t0=$(now_ms)
( for i in $(seq 0 60); do echo "$(( $(now_ms) - t0 )) $(cpu_ms "$SLATE_PID")"; sleep 0.25; done ) > "$OUT.cpu" &
CPU_LOOP=$!
xdotool type --delay 80 "let x = 1;"
sleep 3; shot "$OUT.png"
wait $CPU_LOOP
# Correctness: open a raw string (everything below turns string-coloured),
# then delete it again (everything returns).
xdotool key End Return; xdotool type --delay 80 'let s = r#"'; sleep 4; shot "$OUT-open.png"
for i in $(seq 11); do xdotool key BackSpace; sleep 0.08; done; sleep 4; shot "$OUT-closed.png"
python3 - "$WORK/app.log" "$t0" > "$OUT.frames" <<'PY'
import sys, datetime
t0 = int(sys.argv[2])
for line in open(sys.argv[1]):
    if "editor prepaint" not in line or not line.startswith("["):
        continue
    ts = line[1:].split()[0].rstrip("Z")
    t = datetime.datetime.fromisoformat(ts).replace(tzinfo=datetime.timezone.utc).timestamp() * 1000
    if t >= t0:
        print(int(t - t0))
PY
echo "$(wc -l < "$OUT.frames") frames logged"

#!/usr/bin/env bash
# Record typing into a 125k-line file at human speed, for before/after proof.
#
#   scripts/dev/demo-typing.sh BIN OUT.mp4 [LABEL]
#   SETTLE_REF=after-line.png scripts/dev/demo-typing.sh OLD_BIN before.mp4 [LABEL]
#
# Keys are sent every 80 ms (about 120 wpm); any lag shows as text trailing
# behind. Recording stops once the typed line settles; the script prints how
# long after the last key that took. The video is cropped to the editor and
# stamped with LABEL (no colons: ffmpeg's drawtext treats them as separators).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
source "$HERE/lib-gui.sh"
BIN=$1; OUT=$2; LABEL=${3:-$(basename "$BIN")}
ensure_xvfb
WORK=$(mktemp -d)
trap 'stop_slate; rm -rf "$WORK"' EXIT
make_fixture "$WORK/ws"
python3 -c "import sys; open(sys.argv[2],'w').write(open(sys.argv[1]).read()*10)" \
  "$("$HERE/corpus.sh")/gpui-0.3.0/src/window.rs" "$WORK/ws/big.rs"
launch_slate "$BIN" "$WORK/ws" "$WORK/app.log"
sleep 3
xdotool key ctrl+p; sleep 1; xdotool type --delay 30 big.rs; sleep 1; xdotool key Return; sleep 3
xdotool key ctrl+g; sleep 0.5; xdotool type 60000; xdotool key Return; sleep 2
xdotool key End Return; sleep 2

# Crop: the editor area of the centred 1440x920 window (left of the navigator).
ffmpeg -loglevel error -y -f x11grab -framerate 30 -video_size 1600x1000 -i "$DISPLAY" \
  -vf "crop=1100:360:90:330,drawtext=text='$LABEL':x=12:y=h-34:fontsize=22:fontcolor=white:box=1:boxcolor=black@0.6:boxborderw=6" \
  -c:v libx264 -preset veryfast -pix_fmt yuv420p "$OUT" </dev/null &
FF=$!
sleep 1
t0=$(now_ms)
xdotool type --delay 80 "let message = \"typing in a 125,000-line file\"; // each key: 80 ms"
t1=$(now_ms)
# Keep recording until the app has caught up with the keys: the typed line
# matches SETTLE_REF (a line image a previous run saved), or without one, it
# has not changed for 2 s. (A stalled app also looks unchanged, so give the
# slow build the fast build's line as SETTLE_REF.) At most 90 s.
REF=${SETTLE_REF:-}
LINE="${OUT%.mp4}-line.png"
prev=; stable=0; last_change=$t1; matched=
while [ $(( $(now_ms) - t1 )) -lt 90000 ]; do
  sleep 0.25
  import -window root -crop 1000x30+90+386 +repage "$WORK/line.png" 2>/dev/null
  if [ -n "$REF" ]; then
    ae=$(compare -metric AE -fuzz 10% "$WORK/line.png" "$REF" null: 2>&1 || true)
    if [ "${ae%%[ .]*}" -lt 50 ] 2>/dev/null; then last_change=$(now_ms); matched=1; break; fi
  else
    cur=$(md5sum <"$WORK/line.png")
    if [ "$cur" = "$prev" ]; then stable=$((stable + 1)); else stable=0; last_change=$(now_ms); fi
    prev=$cur
    [ $stable -lt 8 ] || break
  fi
done
cp "$WORK/line.png" "$LINE"
[ -z "$REF" ] || [ -n "$matched" ] || echo "warning: never matched $REF" >&2
sleep 1
kill -INT $FF 2>/dev/null; wait $FF 2>/dev/null || true
shot "${OUT%.mp4}-final.png"
echo "typed in $((t1 - t0)) ms; screen caught up $((last_change - t1)) ms after the last key; video: $OUT"

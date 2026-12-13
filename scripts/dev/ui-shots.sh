#!/usr/bin/env bash
# Screenshots of the main UI surfaces, for before/after proof of UI changes.
#
#   scripts/dev/ui-shots.sh BIN OUTDIR
#
# Writes OUTDIR/welcome.png (workspace welcome page), palette-commands.png
# (command palette filtered to "go"), palette-files.png (go-to-file).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
source "$HERE/lib-gui.sh"
BIN=$1; OUT=$2
mkdir -p "$OUT"
ensure_xvfb
WORK=$(mktemp -d)
trap 'stop_slate; rm -rf "$WORK"' EXIT
make_fixture "$WORK/ws"
launch_slate "$BIN" "$WORK/ws" "$WORK/app.log"
sleep 3
shot "$OUT/welcome.png"
xdotool key ctrl+shift+p; sleep 1; xdotool type --delay 40 "go"; sleep 1
shot "$OUT/palette-commands.png"
xdotool key Escape; sleep 0.5
xdotool key ctrl+p; sleep 1; xdotool type --delay 40 "sess"; sleep 1
shot "$OUT/palette-files.png"
xdotool key Escape
echo "screenshots in $OUT"

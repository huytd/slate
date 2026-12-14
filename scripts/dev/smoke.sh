#!/usr/bin/env bash
# End-to-end smoke test of the real app under Xvfb: drives the main user
# flows with the keyboard, checks each one by its effect (file contents on
# disk, process still alive, no errors logged), and records screenshots and a
# video for the PR.
#
#   scripts/dev/smoke.sh [--bin target/release/slate] [--out target/smoke/NAME] [--no-video]
#
# Exit status is non-zero if any step fails. Report: $OUT/report.md
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
source "$HERE/lib-gui.sh"

BIN=$ROOT/target/release/slate
OUT=$ROOT/target/smoke/$(date +%Y%m%d-%H%M%S)
VIDEO=1
while [ $# -gt 0 ]; do
  case $1 in
    --bin) BIN=$2; shift ;;
    --out) OUT=$2; shift ;;
    --no-video) VIDEO=0 ;;
    *) echo "unknown arg $1" >&2; exit 2 ;;
  esac
  shift
done
[ -x "$BIN" ] || { echo "no binary at $BIN (cargo build --release)" >&2; exit 2; }
rm -rf "$OUT"; mkdir -p "$OUT"
FX=$OUT/workspace
make_fixture "$FX"
# A 125k-line file for the large-file editing step.
python3 -c "import sys; open(sys.argv[2],'w').write(open(sys.argv[1]).read()*10)" \
  "$("$HERE/corpus.sh")/gpui-0.3.0/src/window.rs" "$FX/big.rs"
ensure_xvfb

PASS=0; FAIL=0; ROWS=()
record() { # record STATUS STEP SHOT DETAIL
  local icon; [ "$1" = pass ] && { icon="✅"; PASS=$((PASS+1)); } || { icon="❌"; FAIL=$((FAIL+1)); }
  ROWS+=("| $icon | $2 | $( [ -n "$3" ] && echo "\`$3\`" ) | $4 |")
  printf '%s %-34s %s\n' "$icon" "$2" "$4"
}
check() { # check STEP SHOT DETAIL CMD... : CMD decides pass/fail
  local step=$1 s=$2 detail=$3; shift 3
  if ! alive; then record fail "$step" "$s" "app died"; return; fi
  local deadline=$(( $(now_ms) + 5000 ))  # effects (saves, shell output) land asynchronously
  until "$@"; do
    if [ "$(now_ms)" -ge $deadline ]; then record fail "$step" "$s" "$detail"; return; fi
    sleep 0.2
  done
  record pass "$step" "$s" "$detail"
}
key() { xdotool key --delay 40 "$@"; }
typ() { xdotool type --delay 35 "$1"; }
settle() { sleep "${1:-1}"; }

if [ $VIDEO = 1 ]; then
  ffmpeg -loglevel error -y -f x11grab -framerate 10 -video_size "${SCREEN%x*}" -i "$DISPLAY" \
    -c:v libx264 -preset veryfast -pix_fmt yuv420p "$OUT/smoke.mp4" </dev/null &
  FFMPEG=$!
  settle 0.5
fi

# Debug-level frame trace: lets the idle step count re-renders.
export RUST_LOG=${RUST_LOG:-warn,slate::frame=debug}
launch_slate "$BIN" "$FX" "$OUT/app.log" || { record fail "launch" "" "no window"; }
settle 3
shot "$OUT/01-launch.png"
check "launch (window mapped)" 01-launch.png "${STARTUP_MS}ms to window" true

# 0. Idle: nothing is changing, so nothing should re-render.
settle 1; n0=$(wc -l <"$OUT/app.log"); settle 3
IDLE_RENDERS=$(tail -n +"$((n0 + 1))" "$OUT/app.log" | grep -c "app render" || true)
check "idle: no re-renders" "" "$IDLE_RENDERS renders in 3 s on the welcome page" test "$IDLE_RENDERS" -le 1

# 1. Go to file (Ctrl+P) and edit + save
key ctrl+p; settle; typ "sessions"; settle; shot "$OUT/02-goto-file.png"; key Return; settle 1.5
typ "# smoke-edit"; key Return; key ctrl+s; settle
shot "$OUT/03-edit-save.png"
check "go to file, type, save" 03-edit-save.png "sessions.py line 1 == '# smoke-edit'" \
  bash -c "[ \"\$(head -1 '$FX/requests/sessions.py')\" = '# smoke-edit' ]"

# 2. Go to workspace symbol (Ctrl+Shift+R)
key ctrl+shift+r; settle; typ "Session"; settle; shot "$OUT/04-goto-symbol.png"; key Return; settle
typ "SMOKESYM"; key ctrl+s; settle
check "go to symbol" 04-goto-symbol.png "marker landed on 'class Session'" \
  bash -c "grep -n SMOKESYM '$FX/requests/sessions.py' | grep -q 'class .*Session'"

# 3. Go to line (Ctrl+G)
key ctrl+g; settle; typ "20"; key Return; settle
typ "#L20"; key ctrl+s; settle
shot "$OUT/05-goto-line.png"
check "go to line" 05-goto-line.png "line 20 starts with marker" \
  bash -c "sed -n 20p '$FX/requests/sessions.py' | grep -q '^ *#L20'"

# 4. Undo the last edit
key ctrl+z; key ctrl+s; settle
check "undo + save" "" "marker removed again" \
  bash -c "! grep -q '#L20' '$FX/requests/sessions.py'"

# 4b. Find in file (Ctrl+F): the query jumps to its first match
key ctrl+g; settle; typ "1"; key Return; settle
key ctrl+f; settle; typ "def mount"; settle; shot "$OUT/05b-find.png"
key Escape; settle; key Left; typ "#FIND"; key ctrl+s; settle
check "find in file" 05b-find.png "marker landed on 'def mount'" \
  bash -c "grep -q '#FINDdef mount' '$FX/requests/sessions.py'"

# 4c. Find and replace (Ctrl+Alt+F): Tab moves to the Replace field, Enter
# replaces the current match. Exactly one line may change: keys typed in the
# bar must never reach the document.
cp "$FX/requests/sessions.py" "$OUT/before-replace.py"
key ctrl+alt+f; settle; typ "OrderedDict"; key Tab; typ "ODICT"; settle; shot "$OUT/05c-replace.png"
key Return; settle 0.5; key Escape; settle 0.5; key ctrl+s; settle
check "find and replace" 05c-replace.png "one line changed, OrderedDict → ODICT" \
  bash -c "d=\$(diff '$OUT/before-replace.py' '$FX/requests/sessions.py'); [ \$(grep -c '^>' <<<\"\$d\") = 1 ] && grep '^>' <<<\"\$d\" | grep -q ODICT && grep '^<' <<<\"\$d\" | grep -q OrderedDict"

# 4d. Focus comes back to the editor when a picker is dismissed with Escape, and
# a find opened right after takes the keys (they used to go into the file).
key ctrl+shift+p; settle; key Escape; settle
key ctrl+f; settle; typ "def send"; settle; shot "$OUT/05d-find-after-picker.png"
key Escape; settle; key Left; typ "#PICKFIND"; key ctrl+s; settle
check "picker dismissed → find" 05d-find-after-picker.png "marker landed on 'def send'" \
  bash -c "grep -q '#PICKFINDdef send' '$FX/requests/sessions.py'"

# 4e. Closing a tab hands the keyboard to the tab shown in its place.
key ctrl+p; settle; typ "api.py"; settle; key Return; settle 1.5
key ctrl+w; settle; typ "#AFTERCLOSE"; key ctrl+s; settle; shot "$OUT/05e-after-close.png"
check "close tab → keys reach the next tab" 05e-after-close.png "marker typed into sessions.py" \
  bash -c "grep -q '#AFTERCLOSE' '$FX/requests/sessions.py'"

# 4f. More tabs than fit: the newest (active) tab is scrolled into view. Checked
# by its highlight colour (list_sel, #333331) showing up in the tab bar.
for f in models.py utils.py adapters.py auth.py cookies.py exceptions.py hooks.py structures.py status_codes.py compat.py certs.py help.py; do
  key ctrl+p; settle 0.4; typ "$f"; settle 0.5; key Return; settle 0.5
done
settle; shot "$OUT/05f-many-tabs.png"
ACTIVE_PX=$(convert "$OUT/05f-many-tabs.png" -crop 1300x20+82+48 +repage -fill white -opaque '#333331' -fill black +opaque white -format '%[fx:round(mean*w*h)]' info:)
check "many tabs → active tab in view" 05f-many-tabs.png "$ACTIVE_PX px of the active tab's highlight in the tab bar" \
  test "$ACTIVE_PX" -gt 500

# 4g. The editor's right-click menu, driven by the keyboard: right-click line 9
# ("import os"), Up twice to "Toggle Comment", Enter. The keys must reach the
# menu, not the editor (which would move the caret and insert a line).
key ctrl+p; settle; typ "sessions.py"; settle; key Return; settle 1
key ctrl+Home; settle
xdotool mousemove 382 246 click 3; settle; key Up; key Up; settle 0.5; shot "$OUT/05g-editor-menu.png"
key Return; settle; key ctrl+s; settle
check "editor menu → toggle comment" 05g-editor-menu.png "line 9 == '# import os'" \
  bash -c "[ \"\$(sed -n 9p '$FX/requests/sessions.py')\" = '# import os' ]"
key ctrl+z; key ctrl+s; settle

# 4h. Markdown view: Ctrl+Shift+V renders README.md in place. Keys typed there
# must not edit the file; double-clicking a block ("Requests is available on
# PyPI:", source line 30) goes back to the source with the caret on its line.
key ctrl+p; settle; typ "README.md"; settle; key Return; settle 1
key ctrl+Home; settle
key ctrl+shift+v; settle 1.5
typ "zzz"; settle 0.5; shot "$OUT/05h-markdown-view.png"
xdotool mousemove 400 771 click --repeat 2 --delay 80 1; settle 1.5
typ "#MDV"; key ctrl+s; settle
check "markdown view → double-click → source" 05h-markdown-view.png "no keys reached the file; line 30 starts with the marker" \
  bash -c "! grep -q zzz '$FX/README.md' && sed -n 30p '$FX/README.md' | grep -q '^#MDV'"
key ctrl+z; key ctrl+s; settle

# 5. Edit a 125k-line file
key ctrl+p; settle; typ "big.rs"; settle; key Return; settle 2
key ctrl+g; settle; typ "100000"; key Return; settle
typ "SMOKEBIG"; key ctrl+s; settle 1.5
shot "$OUT/06-large-file.png"
check "edit + save 125k-line file" 06-large-file.png "line 100000 starts with marker" \
  bash -c "sed -n 100000p '$FX/big.rs' | grep -q '^ *SMOKEBIG'"

# 6. Find in files (Ctrl+Shift+F)
key ctrl+shift+f; settle; typ "def merge_setting"; settle 2
shot "$OUT/07-find-in-files.png"
# Clicking the hit opens sessions.py with the caret on the match.
xdotool mousemove 400 220 click 1; settle 1.5
typ "#FIF"; key ctrl+s; settle
check "find in files" 07-find-in-files.png "1 hit; clicking it lands on 'def merge_setting'" \
  bash -c "grep -q '#FIF.*merge_setting\|merge_setting.*#FIF' '$FX/requests/sessions.py'"

# 6b. Results come in path order (ripgrep's own order changes from run to run):
# for resolve_redirects, requests/models.py comes before requests/sessions.py,
# so the third row is its match on line 772.
key ctrl+shift+f; settle; key ctrl+a; typ "resolve_redirects"; settle 2
shot "$OUT/07b-results-order.png"
xdotool mousemove 400 220 click 1; settle 1.5
typ "#ORDER"; key ctrl+s; settle
check "find in files: results in path order" 07b-results-order.png "first file is models.py; its match row opens line 772" \
  bash -c "sed -n 772p '$FX/requests/models.py' | grep -q '#ORDER'"
# Undo it: models.py must not show up in the changes panel (step 8 clicks by position).
key ctrl+z; key ctrl+s; settle

# 7. Terminal (Ctrl+`)
key ctrl+grave; settle 2.5
typ "echo smoke-ok > terminal-ok.txt"; key Return; settle 1.5
shot "$OUT/08-terminal.png"
check "terminal runs a command" 08-terminal.png "terminal-ok.txt written in workspace" \
  bash -c "grep -q smoke-ok '$FX/terminal-ok.txt' 2>/dev/null"

# 7b. The file tree's right-click menu on a folder: "Open in Terminal" starts
# a shell in that folder. Down twice past Collapse/Expand, Enter. The shell
# writes its cwd outside the workspace (the changes panel in step 8 must not
# get a new row).
key ctrl+shift+e; settle
xdotool mousemove 1240 79 click 3; settle; key Down; key Down; settle 0.5; shot "$OUT/08b-tree-menu.png"
key Return; settle 2.5
typ "pwd > '$(cd "$OUT" && pwd)/tree-cwd.txt'"; key Return; settle 1.5
check "tree folder menu → terminal there" 08b-tree-menu.png "shell cwd is requests/" \
  bash -c "grep -q '/workspace/requests\$' '$OUT/tree-cwd.txt' 2>/dev/null"

# 8. Changes / review (Ctrl+Shift+G)
# Clicking a changed file opens its diff, with the keyboard on it: 'v' marks
# the file viewed, which is persisted under .git. (Were it opened as an
# editor instead, 'v' would be typed into the file.)
key ctrl+shift+g; settle 2
shot "$OUT/09-changes.png"
xdotool mousemove 1290 159 click 1; settle 1.5; shot "$OUT/10-diff.png"
key v; settle
check "changes panel → diff → 'v' viewed" 10-diff.png "sessions.py marked viewed in .git/git-review" \
  bash -c "grep -q 'requests/sessions.py' '$FX/.git/git-review/viewed.json' 2>/dev/null"

# 9. New tab (Ctrl+T), save: asks for a name instead of writing "untitled".
# The text has nested brackets: typing each closer steps over the auto-inserted one.
key ctrl+t; settle; typ "print(len([x]))"; key ctrl+s; settle; typ "notes/hello.py"; settle 0.5
shot "$OUT/11-save-as.png"; key Return; settle
check "new tab → save as" 11-save-as.png "notes/hello.py == 'print(len([x]))'; no file named untitled" \
  bash -c "[ \"\$(cat '$FX/notes/hello.py' 2>/dev/null)\" = 'print(len([x]))' ] && [ ! -e '$FX/untitled' ]"

ERRS=$(log_errors "$OUT/app.log")
check "no errors logged" "" "$(echo "$ERRS" | grep -c . || true) error lines" test -z "$ERRS"

stop_slate
[ $VIDEO = 1 ] && { kill -INT "$FFMPEG" 2>/dev/null; wait "$FFMPEG" 2>/dev/null; }

{
  echo "# Smoke test: $PASS passed, $FAIL failed"
  echo
  echo "binary: \`${BIN#$ROOT/}\` · commit \`$(git -C "$ROOT" rev-parse --short HEAD)\`$(git -C "$ROOT" diff --quiet || echo ' (+ uncommitted changes)')"
  echo
  echo "| | Step | Screenshot | Check |"
  echo "|---|---|---|---|"
  printf '%s\n' "${ROWS[@]}"
} > "$OUT/report.md"
echo "report: $OUT/report.md"
[ $FAIL = 0 ]

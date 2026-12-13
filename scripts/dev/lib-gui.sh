# Helpers for driving slate under a virtual X server. Sourced by smoke.sh and
# gui-metrics.sh. Software Vulkan (Mesa lavapipe) does the rendering, so
# absolute frame times are CPU-bound. Compare runs on the same machine only.

export DISPLAY=${SLATE_DISPLAY:-:99}
export VK_ICD_FILENAMES=${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.json}
SCREEN=${SLATE_SCREEN:-1600x1000x24}

ensure_xvfb() {
  if ! xdpyinfo >/dev/null 2>&1; then
    Xvfb "$DISPLAY" -screen 0 "$SCREEN" -nolisten tcp >/dev/null 2>&1 &
    for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && return 0; sleep 0.1; done
    echo "Xvfb failed to start on $DISPLAY" >&2; return 1
  fi
}

now_ms() { date +%s%3N; }

# make_fixture DIR: a small git workspace (Python package from the pinned
# corpus) with one uncommitted change, so every panel has something to show.
make_fixture() {
  local dir=$1 corpus
  corpus=$("$(dirname "${BASH_SOURCE[0]}")/corpus.sh")
  rm -rf "$dir"; mkdir -p "$dir"
  cp -r "$corpus/requests-2.32.3/src/requests" "$corpus/requests-2.32.3/README.md" "$dir/"
  (cd "$dir" && git init -q -b main && git add -A &&
    git -c user.email=fixture@example.invalid -c user.name=fixture commit -qm init &&
    echo "# local change" >> README.md)
}

# launch_slate BIN WORKSPACE LOG: start with a throwaway config dir (no saved
# layout or recents) and wait for the window. Sets SLATE_PID, SLATE_WIN and
# STARTUP_MS (exec to window mapped).
launch_slate() {
  local bin=$1 ws=$2 log=$3 t0
  export XDG_CONFIG_HOME; XDG_CONFIG_HOME=$(mktemp -d)
  t0=$(now_ms)
  RUST_LOG=${RUST_LOG:-warn} "$bin" "$ws" >"$log" 2>&1 &
  SLATE_PID=$!
  SLATE_WIN=
  local deadline=$(( t0 + 60000 ))
  while [ -z "$SLATE_WIN" ] && [ "$(now_ms)" -lt $deadline ] && kill -0 "$SLATE_PID" 2>/dev/null; do
    SLATE_WIN=$(xdotool search --onlyvisible --pid "$SLATE_PID" 2>/dev/null | head -1 || true)
    [ -n "$SLATE_WIN" ] || sleep 0.025  # (xdotool --sync polls at ~1s granularity)
  done
  STARTUP_MS=$(( $(now_ms) - t0 ))
  if [ -z "$SLATE_WIN" ]; then echo "slate window never appeared" >&2; cat "$log" >&2; return 1; fi
  xdotool windowactivate "$SLATE_WIN" >/dev/null 2>&1 || xdotool windowfocus "$SLATE_WIN" >/dev/null 2>&1 || true
}

stop_slate() {
  [ -n "${SLATE_PID:-}" ] && kill "$SLATE_PID" 2>/dev/null; wait "$SLATE_PID" 2>/dev/null || true
  [ -n "${XDG_CONFIG_HOME:-}" ] && [[ "$XDG_CONFIG_HOME" == /tmp/* ]] && rm -rf "$XDG_CONFIG_HOME"
  SLATE_PID=
}

alive() { kill -0 "$SLATE_PID" 2>/dev/null; }

shot() { import -window root "$1"; }

# CPU time (ms) the process has used so far.
cpu_ms() {
  local hz; hz=$(getconf CLK_TCK)
  awk -v hz="$hz" '{ print int(($14 + $15) * 1000 / hz) }' "/proc/$1/stat"
}

rss_mb() { awk '/VmRSS/ { printf "%.1f", $2 / 1024 }' "/proc/$1/status"; }

# Errors in the app log, minus noise that comes from the virtual display itself.
log_errors() {
  grep -E "ERROR|panicked" "$1" | grep -vE "Found no xinput mouse pointers" || true
}

#!/usr/bin/env bash
# One-time (idempotent) setup of a Linux dev box for building, testing,
# benchmarking and screenshotting slate headlessly. Safe to re-run.
#
#   scripts/dev/setup-linux.sh          # everything
#   source scripts/dev/env.sh           # then: cargo test, scripts/dev/check.sh ...
#
# What it does:
#   1. apt: X11/xkb/wayland dev libs (GPUI), Mesa software Vulkan (lavapipe),
#      Xvfb + xdotool + ImageMagick + ffmpeg (headless GUI driving and capture).
#   2. rustup: current stable (gpui 0.3.0 needs a recent std, e.g. DropGuard).
#   3. libghostty-vt (pinned tag vt-1.1.0), built from source with Zig 0.17.0.
#      There is no prebuilt Linux archive. Zig's own HTTP client can't get through
#      an HTTPS proxy and Zig 0.17.0 recompresses cached tarballs in a way that
#      changes their hash, so dependencies are downloaded with curl and
#      extracted straight into ghostty's zig-pkg/<hash>/ before `zig build`.
set -euo pipefail

CACHE=${SLATE_DEV_CACHE:-$HOME/.cache/slate-dev}
GHOSTTY_TAG=vt-1.1.0
ZIG_VERSION=0.17.0.post0
mkdir -p "$CACHE"
log() { printf '\033[1;34m[setup]\033[0m %s\n' "$*"; }

# 1. system packages ---------------------------------------------------------
PKGS=(libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev
      libfontconfig-dev libxcb1-dev mesa-vulkan-drivers xvfb xdotool x11-utils
      imagemagick ffmpeg fonts-dejavu-core ripgrep git curl python3-venv)
missing=()
for p in "${PKGS[@]}"; do dpkg -s "$p" >/dev/null 2>&1 || missing+=("$p"); done
if ((${#missing[@]})); then
  log "apt install ${missing[*]}"
  SUDO=; [ "$(id -u)" = 0 ] || SUDO=sudo
  $SUDO apt-get update -qq
  DEBIAN_FRONTEND=noninteractive $SUDO apt-get install -y -qq "${missing[@]}" >/dev/null
fi

# 2. rust --------------------------------------------------------------------
if command -v rustup >/dev/null; then
  log "rustup update stable"
  rustup update stable >/dev/null 2>&1 || log "rustup update failed; continuing with $(rustc --version)"
fi

# 3. libghostty-vt -----------------------------------------------------------
LIBDIR="$CACHE/libghostty-$GHOSTTY_TAG"
if [ -f "$LIBDIR/libghostty-vt.a" ]; then
  log "libghostty-vt already built: $LIBDIR"
else
  VENV="$CACHE/zig-venv"
  if [ ! -x "$VENV/bin/python" ]; then
    log "installing zig $ZIG_VERSION (PyPI ziglang) + zstandard"
    python3 -m venv "$VENV"
    "$VENV/bin/pip" install -q "ziglang==$ZIG_VERSION" zstandard
  fi
  ZIG=("$VENV/bin/python" -m ziglang)

  SRC="$CACHE/ghostty-src-$GHOSTTY_TAG"
  if [ ! -d "$SRC/.git" ]; then
    log "cloning ghostty $GHOSTTY_TAG"
    git clone -q --depth 1 --branch "$GHOSTTY_TAG" https://github.com/ghostty-org/ghostty "$SRC"
  fi

  log "pre-fetching zig dependencies with curl"
  DL="$CACHE/zig-downloads"; mkdir -p "$DL"
  "$VENV/bin/python" - "$SRC" "$DL" <<'PY'
import hashlib, pathlib, re, shutil, subprocess, sys, tarfile, zipfile
import zstandard
src, dl = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
out = src / "zig-pkg"; out.mkdir(exist_ok=True)
pair = re.compile(r'\.url\s*=\s*"([^"]+)"[^}]*?\.hash\s*=\s*"([^"]+)"', re.S)

def fetch(url):
    f = dl / (hashlib.sha1(url.encode()).hexdigest()[:12] + "-" + url.rsplit("/", 1)[-1].split("?")[0])
    if not f.exists():
        r = subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", str(f), url])
        if r.returncode:
            f.unlink(missing_ok=True); return None
    return f

def extract(f, dest):
    tmp = dest.with_name(dest.name + ".tmp"); shutil.rmtree(tmp, ignore_errors=True); tmp.mkdir()
    head = f.read_bytes()[:4]
    if head[:2] == b"PK":
        zipfile.ZipFile(f).extractall(tmp)
    elif head == b"\x28\xb5\x2f\xfd":  # zstd
        with open(f, "rb") as fh:
            tarfile.open(fileobj=zstandard.ZstdDecompressor().stream_reader(fh), mode="r|").extractall(tmp, filter="tar")
    else:
        tarfile.open(f).extractall(tmp, filter="tar")
    kids = list(tmp.iterdir())
    base = kids[0] if len(kids) == 1 and kids[0].is_dir() else tmp  # zig strips one top dir
    shutil.move(str(base), str(dest)); shutil.rmtree(tmp, ignore_errors=True)

seen, changed = set(), True
while changed:  # packages can declare further dependencies
    changed = False
    for zon in list(src.rglob("build.zig.zon")):
        for url, h in pair.findall(zon.read_text()):
            dest = out / h
            if h in seen or dest.exists():
                seen.add(h); continue
            seen.add(h)
            if url.startswith("git+"):
                continue  # only needed by non-lib-vt targets
            f = fetch(url)
            if f is None:
                print(f"  skipped (not reachable, usually not needed for lib-vt): {url}"); continue
            try:
                extract(f, dest); changed = True
            except Exception as e:
                print(f"  skipped (extract failed: {e}): {url}")
PY

  log "zig build -Demit-lib-vt (a few minutes)"
  (cd "$SRC" && "${ZIG[@]}" build -Demit-lib-vt -Doptimize=ReleaseFast)
  mkdir -p "$LIBDIR"
  cp "$SRC/zig-out/lib/libghostty-vt.a" "$LIBDIR/"
  log "built $LIBDIR/libghostty-vt.a"
fi

# 4. python tools for GUI measurement (keylatency.py) --------------------------
if [ ! -x "$CACHE/py/bin/python" ] || ! "$CACHE/py/bin/python" -c "import Xlib" 2>/dev/null; then
  log "python venv with python-xlib"
  python3 -m venv "$CACHE/py"
  "$CACHE/py/bin/pip" install -q python-xlib
fi

log "done. Next: source scripts/dev/env.sh && cargo test"

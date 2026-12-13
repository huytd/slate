#!/usr/bin/env bash
# Materialise the pinned benchmark corpus (mixed Rust/JS/Python/Go sources,
# SHA-256 verified) and print its path. Idempotent.
set -euo pipefail
CACHE=${SLATE_DEV_CACHE:-$HOME/.cache/slate-dev}
DEST="$CACHE/perf-corpus-v1"
if [ -f "$DEST/.complete" ]; then echo "$DEST"; exit 0; fi

PINS="
92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c https://static.crates.io/crates/gpui/gpui-0.3.0.crate
27a75de515543b1897b26119f93731b385a19aea165a1ec5f0e3acecc229cae7 https://static.crates.io/crates/wgpu-core/wgpu-core-27.0.3.crate
066cf25f0e8b11ee0df221219010f213ad429855f57c494f995590c861a9a7d8 https://static.crates.io/crates/naga/naga-27.0.3.crate
656b45c05d95a5704399aeef6bd0ddec7b2b3531b7c9e900abbf7c4d2190c925 https://static.crates.io/crates/syntect/syntect-5.3.0.crate
6a087ac9e5702a0c9d60fbcd48696012646ec8df1491dea472b150e79fcaf804 https://registry.npmjs.org/lodash/-/lodash-4.17.21.tgz
55365417734eb18255590a9ff9eb97e9e1da868d4ccd6402399eaf68af20a760 https://files.pythonhosted.org/packages/source/r/requests/requests-2.32.3.tar.gz
ceb27b0af3823ea2737928a4d99d125a06175b8512c445cbd9a9ce200ef76842 https://files.pythonhosted.org/packages/source/f/flask/flask-3.0.3.tar.gz
728243623caa67f64e4a0b6c59dde3f762918d9e729266167ba46d8df56c193a https://proxy.golang.org/github.com/gorilla/mux/@v/v1.8.1.zip
"
rm -rf "$DEST.tmp"; mkdir -p "$DEST.tmp/_dl"
cd "$DEST.tmp"
echo "$PINS" | while read -r sum url; do
  [ -n "$url" ] || continue
  f="_dl/$(basename "$url")"
  curl -fsSL --retry 3 -o "$f" "$url"
  echo "$sum  $f" | sha256sum -c --quiet - || { echo "checksum mismatch: $url" >&2; exit 1; }
  case "$f" in
    *.zip) python3 -c "import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extractall('.')" "$f" ;;
    *.tgz) mkdir -p lodash-4.17.21 && tar -xzf "$f" -C lodash-4.17.21 --strip-components=1 ;;
    *) tar -xzf "$f" ;;
  esac
done
rm -rf _dl
# Content is fixed; keep it out of any enclosing repo's ignore rules.
touch .complete
cd .. && rm -rf "$DEST" && mv "$DEST.tmp" "$DEST"
echo "$DEST"

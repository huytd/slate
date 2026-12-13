# Source me: `source scripts/dev/env.sh`. Points the build at the libghostty-vt
# that scripts/dev/setup-linux.sh built. Sets nothing else globally.
SLATE_DEV_CACHE=${SLATE_DEV_CACHE:-$HOME/.cache/slate-dev}
if [ -z "${GHOSTTY_VT_LIB_DIR:-}" ] && [ -f "$SLATE_DEV_CACHE/libghostty-vt-1.1.0/libghostty-vt.a" ]; then
  export GHOSTTY_VT_LIB_DIR="$SLATE_DEV_CACHE/libghostty-vt-1.1.0"
fi
export SLATE_DEV_CACHE

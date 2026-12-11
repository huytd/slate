#!/bin/bash
# `slate` shell command: opens a folder or file in a new Slate window.
#   slate              open the current directory
#   slate path [--base REF]
# Installed into Slate.app/Contents/Resources/bin/slate; symlink it onto your PATH
# (or use "Shell Command: Install 'slate' Command in PATH" from the command palette).

# Resolve symlinks to find the bundle this script lives in.
src="$0"
while [ -L "$src" ]; do
	dir="$(cd -P "$(dirname "$src")" && pwd)"
	src="$(readlink "$src")"
	case "$src" in /*) ;; *) src="$dir/$src" ;; esac
done
APP="$(cd -P "$(dirname "$src")/../../.." && pwd)"

case "$1" in
-h | --help) exec "$APP/Contents/MacOS/slate" --help ;;
esac

# `open` starts the app with cwd=/, so make every path absolute first.
args=()
have_path=0
while [ $# -gt 0 ]; do
	case "$1" in
	--base) args+=("$1" "${2:-}"); shift; [ $# -gt 0 ] && shift; continue ;;
	-*) args+=("$1") ;;
	/*) args+=("$1"); have_path=1 ;;
	*) args+=("$PWD/$1"); have_path=1 ;;
	esac
	shift
done
[ "$have_path" = 1 ] || args=("$PWD" "${args[@]}")

exec open -n -a "$APP" --args "${args[@]}"

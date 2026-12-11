#!/bin/bash
# Build Slate.app (and optionally a .dmg) on macOS.
#
#   scripts/bundle-macos.sh                 # Slate.app for this Mac's CPU → target/macos/Slate.app
#   scripts/bundle-macos.sh --universal     # one app for Apple Silicon + Intel (lipo)
#   scripts/bundle-macos.sh --dmg           # also target/macos/Slate-<version>.dmg
#   scripts/bundle-macos.sh --install       # also copy to /Applications (or ~/Applications)
#                                           #   and link the `slate` shell command
#
# Signing: ad-hoc by default, which is all a locally built app needs. Set
#   SIGN_IDENTITY="Developer ID Application: Name (TEAMID)"
# to sign for distribution (hardened runtime). Notarize the .dmg afterwards with
#   xcrun notarytool submit target/macos/Slate-*.dmg --keychain-profile <profile> --wait
#   xcrun stapler staple target/macos/Slate-*.dmg
# Other knobs: BUNDLE_ID (default dev.slate.editor).
set -euo pipefail

universal=0 dmg=0 install=0
for a in "$@"; do
	case "$a" in
	--universal) universal=1 ;;
	--dmg) dmg=1 ;;
	--install) install=1 ;;
	-h | --help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
	*) echo "unknown option: $a" >&2; exit 2 ;;
	esac
done

[ "$(uname -s)" = Darwin ] || { echo "bundle-macos.sh must run on macOS" >&2; exit 1; }

cd "$(dirname "$0")/.."
ROOT="$PWD"
VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
BUILD="$(git rev-list --count HEAD 2>/dev/null || echo 1)"
BUNDLE_ID="${BUNDLE_ID:-dev.slate.editor}"
OUT="$ROOT/target/macos"
APP="$OUT/Slate.app"
export MACOSX_DEPLOYMENT_TARGET=12.0 # matches LSMinimumSystemVersion in Info.plist; GPUI shaders need macOS 12+

step() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }

if [ "$universal" = 1 ]; then
	command -v rustup >/dev/null || { echo "--universal needs rustup" >&2; exit 1; }
	rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
	for t in aarch64-apple-darwin x86_64-apple-darwin; do
		step "cargo build --release --target $t"
		cargo build --release --target "$t"
	done
	BIN="$OUT/slate-universal"
	mkdir -p "$OUT"
	lipo -create -output "$BIN" target/aarch64-apple-darwin/release/slate target/x86_64-apple-darwin/release/slate
else
	step "cargo build --release"
	cargo build --release
	BIN="target/release/slate"
fi

step "assembling $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/bin"
cp "$BIN" "$APP/Contents/MacOS/slate"
cp assets/macos/Slate.icns "$APP/Contents/Resources/Slate.icns"
cp assets/macos/slate-cli.sh "$APP/Contents/Resources/bin/slate"
chmod +x "$APP/Contents/MacOS/slate" "$APP/Contents/Resources/bin/slate"
sed -e "s/__VERSION__/$VERSION/" -e "s/__BUILD__/$BUILD/" -e "s/__BUNDLE_ID__/$BUNDLE_ID/" \
	assets/macos/Info.plist >"$APP/Contents/Info.plist"
printf 'APPL????' >"$APP/Contents/PkgInfo"
plutil -lint "$APP/Contents/Info.plist" >/dev/null

if [ -n "${SIGN_IDENTITY:-}" ]; then
	step "signing with $SIGN_IDENTITY (hardened runtime)"
	codesign --force --timestamp --options runtime --sign "$SIGN_IDENTITY" "$APP"
else
	step "ad-hoc signing"
	codesign --force --sign - "$APP"
fi
codesign --verify --strict "$APP"

if [ "$dmg" = 1 ]; then
	DMG="$OUT/Slate-$VERSION.dmg"
	step "creating $DMG"
	stage="$(mktemp -d)"
	cp -R "$APP" "$stage/"
	ln -s /Applications "$stage/Applications"
	rm -f "$DMG"
	hdiutil create -quiet -volname "Slate $VERSION" -srcfolder "$stage" -ov -format UDZO "$DMG"
	rm -rf "$stage"
	if [ -n "${SIGN_IDENTITY:-}" ]; then codesign --force --timestamp --sign "$SIGN_IDENTITY" "$DMG"; fi
fi

if [ "$install" = 1 ]; then
	dest=/Applications
	[ -w "$dest" ] || dest="$HOME/Applications"
	mkdir -p "$dest"
	step "installing to $dest/Slate.app"
	rm -rf "$dest/Slate.app"
	cp -R "$APP" "$dest/"
	# refresh LaunchServices so Spotlight/Finder pick up the new icon and version
	/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$dest/Slate.app" 2>/dev/null || true
	link=""
	for d in /opt/homebrew/bin /usr/local/bin "$HOME/.local/bin"; do
		if [ -d "$d" ] && [ -w "$d" ]; then link="$d/slate"; break; fi
	done
	if [ -z "$link" ]; then mkdir -p "$HOME/.local/bin"; link="$HOME/.local/bin/slate"; fi
	if [ ! -e "$link" ] || [ -L "$link" ]; then
		ln -sf "$dest/Slate.app/Contents/Resources/bin/slate" "$link"
		step "linked shell command: $link"
		case ":$PATH:" in *":$(dirname "$link"):"*) ;; *) echo "    (add $(dirname "$link") to your PATH)" ;; esac
	else
		echo "    $link exists and isn't a symlink; leaving it alone" >&2
	fi
fi

step "done: $APP"
if [ "$dmg" = 1 ]; then echo "      $DMG"; fi
if [ "$install" = 1 ]; then echo "      open -a Slate    # or: slate ~/code/project"; fi

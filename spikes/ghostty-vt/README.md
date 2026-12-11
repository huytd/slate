# libghostty-vt spike

Feasibility spike for replacing `alacritty_terminal` with
[libghostty-vt](https://lib.ghostty.org/vt/) (Ghostty's standalone terminal
emulation library). Run on macOS arm64, 2026-12-11.

## Verdict

**Viable, with both supply paths proven.** A hand-written Rust FFI binding
links against libghostty-vt and correctly parses styled text, OSC 8
hyperlinks (per-cell), and OSC 133 prompt semantics — features
`alacritty_terminal` cannot surface at all. A full swap is still a
multi-phase project (PTY loop and render-state mapping are ours to write);
see *Integration plan* below. Nothing in Slate's current frontend
(mouse/key encoding, find, vi mode, IME, rendering) is wasted: most of it
either keeps working against a grid-shaped interface or gets simpler,
because the lib ships its own key/mouse encoders.

## Proven here

- `src/main.rs` — creates a terminal (`ghostty_terminal_new`),
  `ghostty_terminal_vt_write`s SGR + OSC 8 + OSC 133 bytes, reads cells
  back via `ghostty_terminal_grid_ref` + `ghostty_grid_ref_cell` +
  `ghostty_cell_get`. Output: correct text, hyperlink flag on exactly the
  link cells, `semantic_content=2` on the prompt cell.
- Linked two ways with the same bindings, both `SPIKE OK`:
  1. **Prebuilt XCFramework** `ghostty-vt-1.1.0.xcframework.zip` from
     `https://release.files.ghostty.org/libghostty-vt/1.1.0/`
     (fat macOS arm64+x86_64 static archive + full C headers).
  2. **Built from source** (Ghostty `main`, lib version 1.1.1) with
     `zig build -Demit-lib-vt -Demit-xcframework=false -Doptimize=ReleaseFast`,
     deps pre-fetched via `deps/libghostty-vt.txt`. See below.
- Zig note: each libghostty-vt release pins an exact Zig *major.minor*
  (`minimum_zig_version` in `build.zig.zon`; 1.1.x needs 0.17.x — Homebrew
  `zig` 0.17.1 worked).

### Get the library

Prebuilt (fastest on macOS):

```sh
curl -LO https://release.files.ghostty.org/libghostty-vt/1.1.0/ghostty-vt-1.1.0.xcframework.zip
unzip ghostty-vt-1.1.0.xcframework.zip
# point GHOSTTY_VT_LIB_DIR at ghostty-vt.xcframework/macos-arm64_x86_64
```

From source (needed for Linux/other arches, or to avoid shipping binaries):

```sh
git clone --depth 1 https://github.com/ghostty-org/ghostty.git
cd ghostty
ZIG_GLOBAL_CACHE_DIR=$PWD/../offline-cache ./nix/build-support/fetch-zig-cache.sh deps/libghostty-vt.txt
ZIG_GLOBAL_CACHE_DIR=$PWD/../build-cache zig build \
  --system $PWD/../offline-cache/p \
  -Demit-lib-vt -Demit-xcframework=false -Doptimize=ReleaseFast \
  --prefix $PWD/../install
```

The build cache dir must be *empty* (see upstream
`PACKAGING-LIBGHOSTTY.md`). Gotcha found during the spike: if the `.dylib`
sits next to the `.a`, `ld` links the dylib and the binary then needs
`@rpath/libghostty-vt.1.dylib` at runtime — point the linker at a
static-only directory.

### Run the spike

```sh
GHOSTTY_VT_LIB_DIR=/path/to/lib-dir-with-libghostty-vt.a cargo run --release
```

## API shape (from the 1.1.0 headers)

The lib is deliberately frontend-complete; headers under
`ghostty/vt/*.h` cover: terminal core + callbacks (PTY write replies,
title, clipboard, bell, resize…), a dedicated **render state** API for
drawing (`ghostty_render_state_*`, row iterators, dirty rows — the grid-ref
API used here is documented as too slow for painting frames), **key and
mouse encoders** (`ghostty_key_encoder_set_from_terminal`,
`ghostty_mouse_encoder_set_from_terminal` — they take modes from the
terminal, so kitty keyboard/mouse reporting come for free), search,
selection, paste, focus, OSC parsing (incl. cwd), modes, and
`kitty_graphics.h` for image placements. Upstream maintains an ABI
manifest (`zig build test-lib-vt-abi`) with an additive-only policy for
1.x, which makes FFI against a pinned release reasonable.

Not yet exercised by this spike: render-state iteration, the encoders,
callbacks, graphics presentation, and the threading/locking contract
(assume an external mutex, like today's `FairMutex<Term>`).
`ghostty_terminal_new` is documented as not thread-safe to feed
concurrently with reads; Slate already serializes everything through one
lock, so that should carry over.

## Integration plan (when we do the swap)

1. **Bindings** — a `sys` module with hand-written `repr(C)` decls for the
   subset used (terminal lifecycle, vt_write/resize, render state, style
   lookup, callbacks, encoders, search/selection). Pin a vt release;
   upstream's ABI manifest makes drift detectable.
2. **PTY loop** — ours to write (the lib has no PTY): `openpty` + spawn via
   `libc`, a reader thread feeding `ghostty_terminal_vt_write`, a writer
   queue fed by UI input and lib write-callbacks, `TIOCSWINSZ` on resize,
   `waitpid`/SIGCHLD for exit. This replaces `alacritty_terminal`'s
   `EventLoop`/`tty` modules (~the current `TermPane` plumbing).
3. **Rendering** — map render-state rows/cells/styles onto the existing
   prepaint pipeline (rows of `(col, glyph, fg, bg, flags, …)`), and
   graphics placements onto a GPUI image paint (API exists; verify
   reshape/anchor semantics against `kitty_graphics.h`).
4. **Input** — switch `encode_key`/`encode_mouse_seq` to the lib encoders
   (`set_from_terminal` after mode changes); paste/focus via the lib's
   helpers. Keep our IME layer (that's GPUI-side regardless).
5. **Features unlocked** — OSC 133 prompt jump (Cmd-↑/↓), OSC 7 cwd
   inheritance for new panes + tab subtitle, Kitty graphics, then delete
   the `alacritty_terminal` dependency.
6. **Distribution decision** — how builds get the lib: vendored prebuilt
   archives per platform (simple, binary in repo), download at build time
   (network in `build.rs` — avoid), or Zig source build in CI (needs the
   pinned Zig per release + the deps tarball). Decide before phase 1
   lands; the spike proves both prebuilt and source routes work.

## Why not done in the spike

The swap touches every part of `terminal.rs` (PTY, events, rendering,
input). Doing it blind, without GUI testing at each phase, risks
regressing a terminal that currently passes its full test suite. The
spike de-risks the unknowns that matter (linking, ABI shape, build
paths, OSC 8/133 visibility); phases 2–3 are the long pole and want
interactive testing against real TUIs.

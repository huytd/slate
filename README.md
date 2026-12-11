# slate

A small, fast native code editor written in Rust. It has four main features:

- **Jump to any symbol.** Functions, types, methods, constants and variables, with no LSP. A single ripgrep pass indexes the workspace, then a per-language regex table extracts names and kinds.
- **Terminal panes.** Real PTY shells (libghostty-vt) with 256/true colour, alternate screen (vim, less, htop), Kitty keyboard/graphics, mouse reporting (all buttons, via the lib's encoders), scrollback search (⌘F), OSC 133 prompt jumps (⌘↑/⌘↓) and OSC 7 cwd inheritance for new panes, vi copy-mode (⌃⇧Space), per-pane zoom (⌘= / ⌘- / ⌘0), a right-click menu, clickable OSC 8 and plain-text links (⌘-click), and IME composition. An exited shell's tab stays open showing `[process exited]` until closed. Panes report `TERM_PROGRAM=slate` (plus `TERM_PROGRAM_VERSION`), so shell-integration scripts keyed on other terminals' names won't fire.
- **Drag-and-drop layout.** Every panel is a tab. Drag a tab to split any edge or stack tabs. The layout is saved per workspace.
- **Branch review.** Shows the merge-base of your base branch against the working tree: every commit on the branch plus staged, unstaged and untracked changes. Each changed file opens as an editable view of the working file with added/modified/deleted gutter markers and line tints; a diff button switches to the full-file unified diff with word-level highlights. Open files also get the same gutter markers against the base.

## The window

Built-in **Slate Warm** theme (other syntect themes are in the settings menu), Lucide icons.

```
┌ ● ● ●  ‹ ›  (main.rs) (app.rs ×)          ⋯ │ ▤ ≋ ≡ ⌕  rail on outer edge       ┐
│ ╭─────────────────────────────────────────╮ │ ╭─────────────────────────────────╮ │
│ │ editor                                  │ │ │ ▾ src                       3   │ │
│ │                                         │ │ │   ▾ ui/widgets              2   │ │
│ ╰─────────────────────────────────────────╯ │ │       button.rs             U   │ │
│  (bash) (bash 2)                      + ⋯   │ │   editor.rs                 M   │ │
│ ╭─────────────────────────────────────────╮ │ │                                 │ │
│ │ terminal                                │ │ │ ⎇ feature  ≋ 5      12:4      │ │
│ ╰─────────────────────────────────────────╯ │ ╰─────────────────────────────────╯ │
└─────────────────────────────────────────────┴─────────────────────────────────────┘
```

- **Tabs live in the title row.** Every tab group is a card whose pill tabs sit on the window background. On macOS the top-left group leaves room for the window buttons, then back / forward. Empty title-row space drags the window, and double-clicking it zooms. Pills are compact: long names are ellipsised, and an unsaved editor shows a dot where the × sits. Each group has a **⋯** menu (Split Right, Split Down, Close Others, Close All, Reveal in Files). Terminal groups also have **+**.
The exposed background around the cards — title band, side gutters and bottom strip — carries a very short, subtle diagonal gradient from a randomly tinted sidebar-side top corner (new hue each launch) fading quickly into the plain window colour, like a faint glass sheen; the cards carry a quiet, darker outline.
- **Navigator (left or right):** an icon rail down its outer edge switches between **Files** (tree with git colours), **Changes** (the branch diff as a collapsible tree; see below; badge shows the change count), **Outline** (symbols in the current file, with the one around the cursor named in the header) and **Search** (find in files). The rail's bottom holds the terminal-panel toggle, a left/right dock toggle and the settings menu; clicking the active view's icon again hides the navigator. The panel footer is a slim status row: branch, change count and cursor position (hover for language, line endings and indentation; click for Go to Line). ⌘B hides it, and a "‹ Files" pill in the title row brings it back. Drag the inner edge to resize; dock it on either side from the rail or the settings menu.
- **No status bar and no breadcrumb row.** Messages ("Saved", "Reloaded …") appear as a toast at the bottom of the editor area. The tab tooltip shows a file's path, and tabs whose names clash also show their folder.
- **Palette:** a centred, Spotlight-style search field (⌘P files, ⌘T symbols, ⌘R symbols in this file, ⌘⇧P commands, ⌃G line).
- **Terminal panel:** off by default (including after Reset Layout); ⌘J shows it and keeps the shells running while hidden, ⌃` focuses it and ⌃⇧` opens another.

### Changes tree

Shows changes since the merge-base of the base branch. That covers every commit on the branch, plus staged, unstaged and untracked files, grouped by folder:
- Single-child folder chains merge into one row (`ui/widgets`).
- Each folder shows how many changed files it holds, or a ✓ once all of them are viewed.
- Files show their status letter (A M D R U). Hovering a file shows `+added −deleted` and a ✓ to mark it viewed. Viewed files are struck through.
- Click a file to open it in the review pane, already editable, with change markers and line tints. A toolbar button switches to the unified diff; `e` opens the file as a normal editor tab.
- In the unified diff, `]` / `[` and `n` / `p` follow the tree's order, and `v` marks the file viewed and jumps to the next unviewed one. Double-click a line (or press `i`) to return to the editable view at that line.
- The header holds the base ref (editable), the line totals, collapse/expand-all and refresh.

## Build and run

```sh
cargo build --release
./target/release/slate ~/code/project          # open a folder
./target/release/slate src/main.rs             # open a file (its git repo becomes the workspace)
./target/release/slate . --base origin/develop # review against another base
```

### macOS app

```sh
scripts/bundle-macos.sh --install      # build Slate.app, copy it to /Applications, link the `slate` command
```

That gives you Slate in Launchpad, Spotlight and the Dock, plus `slate .` in any terminal. Other options:

| Command | Result |
| --- | --- |
| `scripts/bundle-macos.sh` | `target/macos/Slate.app` for this Mac's CPU |
| `… --universal` | one app for Apple Silicon and Intel (needs `rustup`) |
| `… --dmg` | also `target/macos/Slate-<version>.dmg` with an Applications shortcut |
| `SIGN_IDENTITY="Developer ID Application: …" …` | signs with the hardened runtime for distribution, instead of ad-hoc |

How the app behaves:
- **From Finder, the Dock or Spotlight**, it reopens your last workspace. On the very first launch it opens with no folder (nothing indexed) and an Open Folder button.
- **From a terminal**, `slate [path] [--base REF]` opens that folder or file in a new window. The command is a small launcher inside the bundle (`Contents/Resources/bin/slate`). If you skipped `--install`, run *Shell Command: Install 'slate' Command in PATH* from the command palette.
- **PATH:** apps started from Finder get a minimal PATH, so at launch Slate asks your login shell for its PATH. Homebrew's `rg` and `git` are found the same way as in your terminal, and terminal panes are login shells.
- **One workspace per window.** Open Folder, the welcome page's folder list and *File: New Window* (⌘⇧N — an empty window with no folder, like `slate --no-folder`) each start a new window. An empty window's welcome page and Files panel offer both Open Folder and Open File; picking either replaces the empty window.
- **Icon:** `assets/macos/Slate.icns`. Regenerate it with `python3 scripts/make-icon.py assets/macos` (needs Pillow).

**Requirements:**
- `rg` (ripgrep) must be on PATH. slate also checks `/opt/homebrew/bin`, `/usr/local/bin` and `~/.cargo/bin`, or you can set `SLATE_RG`.
- `git` is used for the review panels.
- A C compiler is needed for syntect's Oniguruma regex engine. Xcode command-line tools or build-essential are enough.
- A current stable Rust (GPUI 0.3 needs a recent rustc; `rustup update stable` if yours is old).
- On macOS, GPUI compiles its Metal shaders at build time: run `xcodebuild -downloadComponent MetalToolchain`
  once if `cargo build` fails with "missing Metal Toolchain". The built app needs macOS 12 or later.

**Font:** The code font is the first one found among the Nerd Font variants of JetBrains Mono / Fira Code / Cascadia Code, then JetBrains Mono, Fira Code, Cascadia Code, SF Mono, Menlo and DejaVu Sans Mono. Terminals additionally fall back to emoji/Nerd fonts for glyphs the mono font lacks. Set `SLATE_FONT=/path/to/font.ttf` to choose a different one.

## Keys

On Linux and Windows, ⌘ is Ctrl and ⌥ is Alt.

| Key | Action |
| --- | --- |
| ⌘P | Go to file. Fuzzy matching; `name:42` jumps to a line. |
| ⌘T | Go to symbol in the workspace. |
| ⌘R / ⌘⇧O | Go to symbol in the current file. |
| ⌃G | Go to line. |
| F12 / ⌘-click | Go to definition. One match jumps straight there; several open a picker. No recognized definition falls back to global-search results in the Search navigator. |
| ⇧F12 | Find references (whole-word ripgrep search). |
| ⌃- / ⌃⇧- (macOS), Alt+← / Alt+→ (others) | Navigate back / forward. Mouse back and forward buttons also work. |
| ⌘⇧F | Find in files. |
| ⌘F / ⌥⌘F | Find in file / find and replace. |
| ⌃` / ⌃⇧` | Focus the terminal / open another terminal. |
| ⌘B / ⌘J | Toggle the navigator / the terminal panel. |
| ⌘⇧E / ⌘⇧G | Navigator: Files / Changes (branch review). |
| ⌘⇧P | Show all commands, including Reset Layout and Next Color Theme. |
| ⌘⇧N | New Window: open a new empty window, then choose a file or folder there. Also in the command palette as *File: New Window*. |
| ⌘O | Open Folder in a new window. |
| ⌘S, ⌥⌘S, ⌘W | Save, save all, close tab. |
| ⌘/ | Toggle comment. |
| ⌥↑ / ⌥↓ | Move lines up / down. |
| ⌘⇧K | Delete line. |
| ⌘⇧D | Duplicate line. |
| ⌘D | Select word, then the next occurrence. |
| ⌘] / ⌘[ | Indent / outdent. |
| ⌘= / ⌘- / ⌘0 | Increase / decrease / reset font size. |

**In the review diff:**
- `n` / `p` go to the next / previous change, continuing across files.
- `]` / `[` go to the next / previous file.
- `v` marks the file as viewed and jumps to the next unviewed file.
- `e` opens the editor at the line on screen. Double-clicking a line opens the editor there.

## How symbol jump works

1. On startup and whenever the window regains focus, `rg` runs once over the workspace. It uses the union of every language's definition patterns and respects .gitignore.
2. Each hit is re-checked in-process against the patterns for that file's language, which yields the name, kind and column. On a 2-CPU VM this took about 0.2 s for a 150-file workspace.
3. Saving a file rescans it in-process. Unsaved buffers are scanned live, so the outline and go-to-definition see your edits.
4. Go-to-definition (F12 / ⌘-click) consults the index plus the live symbols of the current buffer, then ranks candidates as follows:
   - Types and functions come first, then methods, modules and macros, then constants.
   - `impl Foo` blocks only count when nothing else matches.
   - Indented locals only count in the current file; top-level variables (`export const config = …`, `MAX = 10`) are kept as cross-file definitions.
   - One match jumps straight there; several open a picker.
5. If the index has no definition — it is still building, or its patterns missed one — the name is looked up on demand: `rg` finds every line mentioning it and the same per-language patterns extract real definitions from those lines. If that still finds nothing, the jump falls back to global search: the Search navigator shows exactly what ⌘⇧F returns for the word (fixed-string, smart-case substring), so any occurrence global search can see is clickable there too. References remain available explicitly via ⇧F12 (whole-word).

**Supported languages:** Rust, Python, JS/TS (including JSX/TSX, Vue and Svelte), Go, C/C++/ObjC/CUDA, Java, Kotlin, Scala, C#, Swift, Dart, Ruby, PHP, Lua, Zig, Elixir, shell, Haskell, OCaml, Lisp dialects, Markdown headings, TOML tables, CSS variables, SQL, protobuf, Terraform, Nix, Julia and R. To add a language, add a row to `langs()` in `src/symbols.rs`.

## Layout

```
src/
  main.rs       CLI, window, Finder-launch handling
  platform.rs   app-bundle detection, login-shell PATH, recent workspaces, `slate` command install
  app.rs        navigator, split-tree tab groups + title-row chrome, toasts, shortcuts, history, persistence
  input.rs      single-line text input entity (IME-aware; palette/search/find fields)
  theme.rs      UI colour tokens (warm dark / light)
  icons.rs      Lucide icon font, file-type icons, UI fonts
  doc.rs        rope buffer, selection, grouped undo/redo, editing commands (unit-tested)
  editor.rs     editor widget: draws visible lines only, input, find/replace, gutter markers
  syntax.rs     incremental syntect highlighting with checkpoints + idle-time catch-up
  symbols.rs    language table, ripgrep index, text search (unit-tested)
  palette.rs    fuzzy palette (nucleo): files, symbols, lines, commands
  panels.rs     file tree, outline, search results
  terminal.rs   terminal pane UI: grid renderer, input, find, vi mode (unit-tested)
  terminal/ghostty.rs   libghostty-vt FFI wrapper: terminal, render snapshot, encoders, search
  terminal/pty.rs       PTY spawn/read/write/resize threads
  review.rs     Changes tree + full-file diff view
  git.rs        merge-base, changed files, viewed marks
  diff.rs       full-context diff parsing + word-level diff
```

**Where things are stored:**
- The recent-workspace list (`recent-workspaces.json`) is kept with the settings.
- Layout and settings are kept in `~/Library/Application Support/slate` on macOS and in `~/.config/slate` elsewhere.
- Review "viewed" marks are kept in `.git/git-review/viewed.json`. This is the same file the git-review TUI uses.

**Terminal backend:** libghostty-vt, wrapped in `src/terminal/ghostty.rs` (PTY layer in `src/terminal/pty.rs`). `build.rs` pins vt 1.1.0:

- macOS: downloads the prebuilt XCFramework from `release.files.ghostty.org` (SHA-256 verified) into `target/ghostty-vt-cache/` on first build; no Zig or network needed afterwards.
- Any platform: set `GHOSTTY_VT_LIB_DIR` to a directory containing only `libghostty-vt.a` (if the `.dylib` sits beside it, the linker picks that instead and the binary then needs `@rpath/libghostty-vt.1.dylib` at runtime).
- Linux from source: clone ghostty at the matching `vt-1.1.0` tag, pre-fetch deps with `./nix/build-support/fetch-zig-cache.sh deps/libghostty-vt.txt`, then `ZIG_GLOBAL_CACHE_DIR=<empty dir> zig build --system <cache>/p -Demit-lib-vt -Demit-xcframework=false -Doptimize=ReleaseFast --prefix <dir>` and point `GHOSTTY_VT_LIB_DIR` at a static-only copy of `<dir>/lib`. The Zig version must match the release's `minimum_zig_version` major.minor exactly (1.1.x needs 0.17.x), and the build cache dir must be empty.

## Credits

- Icons: [Lucide](https://lucide.dev) (ISC, `assets/LUCIDE-LICENSE.txt`). The per-language file colours come from the [Seti UI](https://github.com/jesseweed/seti-ui) theme (MIT).
- UI: [GPUI](https://crates.io/crates/gpui/0.3.0) 0.3.0 (Apache-2.0), Zed's GPU-accelerated framework.
- `vendor/gpui-macros`: [gpui-macros](https://crates.io/crates/gpui-macros/0.3.0) 0.3.0 (Apache-2.0), vendored with a one-line stable-rustc fix. See `vendor/gpui-macros/PATCH.md`.

# slate

A small, fast native code editor written in Rust on [GPUI](https://crates.io/crates/gpui/0.3.0).

<img width="1563" height="1010" alt="image" src="https://github.com/user-attachments/assets/52b0ab08-9eac-4fe8-b4e3-5ff9c60662ef" />

## Features

- **Go to any symbol, no LSP.** A single ripgrep pass indexes the workspace; per-language regex tables extract names and kinds. Saved and edited buffers rescan in-process, so results are always current.
- **Terminal panes.** Real PTY shells via libghostty-vt: true colour, alternate screen (vim, htop), Kitty keyboard/graphics, mouse, scrollback search, vi copy-mode, per-pane zoom.
- **Drag-and-drop layout.** Every panel is a tab; drag tabs to split or stack. The layout is saved per workspace.
- **Branch review.** Shows everything since the merge-base with your base branch — commits, staged, unstaged and untracked changes — with gutter markers in an editable view or a full unified diff.
- **Navigator.** Files, Changes, Outline and Search in one dockable sidebar.
- **Markdown view.** ⇧⌘V renders a `.md` tab in place: headings, lists and task lists, quotes, tables, syntax-coloured code, local images, and Mermaid diagrams (drawn natively, no browser). Links open files and jump to headings; double-click goes back to the source at that line.

## Build and run

Requirements: a current stable Rust, `rg` and `git` on PATH, Xcode command-line tools, and the Metal Toolchain (`xcodebuild -downloadComponent MetalToolchain`).

```sh
cargo build --release
./target/release/slate ~/code/project          # open a folder
./target/release/slate src/main.rs             # open a file
./target/release/slate . --base origin/develop # review against another base
```

Linux (X11 or Wayland): `scripts/dev/setup-linux.sh` installs the system libraries and builds libghostty-vt from source. Then `source scripts/dev/env.sh` and build as above. For the test, benchmark and screenshot workflow, see [docs/IMPROVING.md](docs/IMPROVING.md).

macOS app bundle:

```sh
scripts/bundle-macos.sh --install   # builds Slate.app, installs to /Applications, links `slate`
```

## Keys

On Linux and Windows, ⌘ is Ctrl and ⌥ is Alt. The full list, with each key as
bound on your platform, is in the command palette (⇧⌘P).

| Key | Action |
| --- | --- |
| ⌘P / ⇧⌘R / ⌘R / ⌃G | Go to file / workspace symbol / file symbol / line |
| ⌘T | New tab |
| F12, ⇧F12 | Go to definition, find references |
| ⌃- / ⌃⇧- (Linux, Windows: Alt+← / Alt+→) | Back / forward |
| ⌘F, ⌥⌘F, ⇧⌘F | Find / replace in file, find in files |
| ⌘B / ⌘J | Toggle navigator / terminal panel |
| ⌃` / ⌃⇧` | Focus / new terminal |
| ⌘S, ⌘W | Save, close tab |
| ⌘/ | Toggle comment |
| ⌥↑ / ⌥↓ | Move line |
| ⇧⌘V | Markdown: rendered view / source |

## Layout

```
src/
  main.rs, platform.rs   CLI, window, app-bundle and PATH handling
  app.rs, input.rs       app shell, tab groups, navigator, toasts, text inputs
  doc.rs, editor.rs      rope buffer, editing, editor widget
  syntax.rs, theme.rs    highlighting, colours
  symbols.rs             language table, ripgrep index, search
  palette.rs, panels.rs  command palette, file tree / outline / search views
  markdown.rs            markdown view (pulldown-cmark, Mermaid via mermaid-rs-renderer)
  terminal.rs, terminal/ terminal UI + libghostty-vt FFI + PTY
  review.rs, git.rs, diff.rs   branch review
```

Settings and layout live in `~/Library/Application Support/slate` (macOS) or `~/.config/slate`.

## Credits

[Lucide](https://lucide.dev) icons (ISC), Seti UI file colours (MIT), [GPUI](https://crates.io/crates/gpui/0.3.0) 0.3.0 (Apache-2.0). `vendor/gpui-macros` is a vendored copy with a one-line stable-rustc fix.

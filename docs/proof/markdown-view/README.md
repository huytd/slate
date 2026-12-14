# Markdown view mode, with Mermaid diagrams

Requested: a viewing mode for markdown in the editor, with Mermaid support.

A `.md` tab switches in place between its source and a rendered view. Use
**Ctrl+Shift+V** (⇧⌘V on macOS), the eye button in the tab bar, or
"Markdown: Toggle Preview" in the command palette. The terminal keeps
Ctrl+Shift+V for paste: the binding only applies in the editor and the
markdown view.

## README.md

| Before (main): Ctrl+Shift+V does nothing | After |
|---|---|
| ![before](before-readme.png) | ![after](after-readme.png) |

## Everything it renders

| Before | After |
|---|---|
| ![before](before-showcase.png) | ![after](after-showcase.png) |

The view renders:
- headings
- **bold**, _italic_, `code`, ~~strike~~ and links
- nested and numbered lists, and task lists
- nested quotes
- code coloured by its fence's language
- tables with column alignment
- rules
- local images (remote images and badges show their alt text)

## Mermaid

```` ```mermaid ```` fences are drawn as diagrams. The SVG comes from
[mermaid-rs-renderer](https://crates.io/crates/mermaid-rs-renderer), in pure
Rust with no browser or JavaScript, and GPUI draws it. Supported diagrams
include flowcharts, sequence, class and state diagrams, pie charts and Gantt
charts. Diagrams use the renderer's dark or light theme to match the editor,
on the code block's colour.

| Dark theme | Light theme (GitHub) |
|---|---|
| ![dark](after-diagrams.png) | ![light](after-diagrams-light.png) |

A diagram that doesn't parse shows its source with the renderer's message
under it:

![error](after-diagrams-end.png)

## Working with it

- **Position is kept.** The view opens at the block holding the caret. Going
  back to the source puts the caret on the caret's block, if it is still on
  screen, else on the block at the top.
- **Double-click** a block to go back to the source with the caret on its
  line.
- **Links:**
  - `https://` links open in the browser.
  - `other.md#heading` opens that file rendered, scrolled to the heading.
  - `#heading` scrolls this view.
- **Keys:** ↑/↓, PageUp/PageDown, Space, Home/End scroll. Keys typed in the
  view never reach the hidden source: the view takes the editor's focus
  handle, and the source's text input isn't mounted while the view shows.
- A scrollbar shows the position and can be clicked or dragged.

## Change

- `src/markdown.rs` (new):
  - `parse` uses pulldown-cmark to turn the text into a flat list of
    `Block`s. Each block has a source line, a quote depth, a list depth and a
    bullet, so lists and quotes need no nested elements.
  - `link_target` and `slug` resolve links. `block_at_line` maps a source
    line to its block.
  - `Preview` holds a tab's view mode, its parse (redone when the document's
    version changes), its highlighted code blocks and its Mermaid diagrams.
    Diagrams are cached by (source, look), so an edit elsewhere doesn't
    redraw them.
  - The view is a virtualized GPUI `list` of blocks, built with styled text
    runs.
  - `render_mermaid` wraps the renderer in `catch_unwind`, so bad input can't
    crash the editor.
- `src/syntax.rs`: `highlight_code` picks the syntax from a fence's language
  name (`rust`, `py`, `console`…).
- `src/icons.rs`: `prose_family`. GPUI's Linux UI font is IBM Plex Sans.
  Where it isn't installed, the fallback had no bold or italic faces, so
  rendered **bold** looked like plain text. The view now uses an installed
  sans font that has those faces.
- `src/app.rs`:
  - `toggle_markdown`, `markdown_element`, `markdown_source_at` and
    `follow_markdown_link`.
  - The tab-bar button.
  - The action, palette entry and scoped key bindings.
  - `shortcut_labels` now falls back to a scoped binding. The keymap test
    caught that the palette showed no key for the new command.

## Tests

- Unit tests (8):
  - `markdown_blocks_keep_their_text_styles_and_source_lines`
  - `markdown_lists_and_quotes_flatten_with_depth_and_bullets`
  - `markdown_tables_and_image_rows`
  - `markdown_links_resolve_to_urls_files_and_anchors`
  - `markdown_source_lines_map_to_blocks`
  - `markdown_file_types`
  - `mermaid_fences_render_to_svg_or_say_why_not`
  - `the_view_draws_mermaid_blocks_and_reuses_them_across_edits`
- `advertised_shortcuts_come_from_the_keymap` also checks the new command's
  key.
- New smoke step "markdown view → double-click → source":
  - It opens README.md, presses Ctrl+Shift+V and types `zzz`, which must not
    reach the file.
  - It then double-clicks the "Requests is available on PyPI:" paragraph,
    types a marker and saves. The marker must start source line 30.
  - The step fails on main and passes here.

  ![smoke](smoke-markdown-view.png)
- `check.sh`: all checks passed, 0 warnings, 77 tests ×3, smoke 21/21
  ([`smoke-report.md`](smoke-report.md)).

## Speed

[`perf-ab.md`](perf-ab.md), against main: 0 improved, 0 regressed, 42 unchanged. The view only does work while it is open. New benchmarks on naga's 55 KB CHANGELOG.md (747 blocks): parsing takes 0.54 ms; opening the view, which parses and colours every code block, takes 0.52 ms. Rendering one Mermaid diagram takes 0.1–1 ms, plus about 35 ms the first time, while the renderer loads fonts. Diagrams are cached, so later renders reuse them.

## Not done

- Remote images (badges) show their alt text; they aren't downloaded.
- Text in the rendered view can't be selected or copied yet. Double-click
  goes to the source instead.
- Whether a tab is in the rendered view isn't saved across restarts.

# UI round 4: context menus

The audit's next pass looked at right-click menus and found:
- Right-clicking in the editor did nothing.
- Menus opened at the pointer whatever the room, so near the bottom or right
  edge they ran off the window.
- Menus ignored the keyboard. Escape, Up/Down and Enter went to the editor
  underneath.
- Shortcuts were padded into labels with spaces.
- A tab's hover tooltip covered the first item of the tab's own menu.

## The editor has a right-click menu

| Before (round 3) | After |
|---|---|
| ![before](before-editor-right-click.png) | ![after](after-editor-right-click.png) |
| Nothing happens. | Cut, Copy, Paste · Go to Definition, Find References · Toggle Comment, Select All, with the editor's own shortcuts. |

The caret moves to the click unless the click is inside the selection, so the
menu acts on what you clicked. Cut, Paste and Toggle Comment are left out for
read-only files.

## Menus open where they fit

Right-click near the bottom of the window:

| Before | After |
|---|---|
| ![before](before-near-bottom-edge.png) | ![after](after-near-bottom-edge.png) |

Near the right or bottom edge the menu opens to the left of or above the
pointer. If it is too tall either way, it is pushed back inside the window.

## Menus take the keyboard

Right-click `import time`, press Up twice, then Enter:

| | Before | After |
|---|---|---|
| Up, Up | ![before](before-up-up.png) | ![after](after-up-up.png) |
| Enter | ![before](before-enter.png) | ![after](after-enter.png) |

Before, there was no menu, and Enter inserted a line. After, Up wraps to the
bottom item and skips separators, and Enter runs "Toggle Comment". Escape
closes the menu.

## Tab menu: no tooltip on top

| Before | After |
|---|---|
| ![before](before-tab-menu.png) | ![after](after-tab-menu.png) |

## Change

- **Editor right-click.** `EditorEvent::ContextMenu`; the app builds
  `editor_menu_items`, and `EditorView::menu_command` runs the picked command.
- **Placement.** `menu_origin` decides where the menu goes, from its size
  (`menu_size`) and the window's.
- **Keyboard.** A keystroke interceptor, which runs before key bindings, hands
  Escape, Up, Down and Enter to an open menu (`menu_key`, `menu_step`). A
  key-down listener came too late: the editor's own Up/Enter bindings fire
  first.
- **Shortcuts.** Shown right-aligned and dimmed (`split_shortcut`). The editor
  menu's shortcuts come from the editor's key bindings (`editor_shortcut`).
- **Tooltips.** Tab tooltips are off while a menu is open.

## Tests

- Unit:
  - `menus_open_where_they_fit`
  - `arrow_keys_walk_menu_items_past_separators`
  - `menu_labels_carry_their_shortcut`
  - `the_editor_menu_shows_the_editors_own_keys`
- Smoke, new step "editor menu → toggle comment": right-click line 9, press Up
  twice, then Enter, and line 9 must be `# import os`. It fails on round 3 and
  passes here. ![smoke](smoke-editor-menu.png)
- `check.sh`: all checks passed, 0 warnings, 68 tests ×3, smoke 19/19
  ([`smoke-report.md`](smoke-report.md)).

## Speed

[`perf-ab.md`](perf-ab.md), against round 3: 0 improved, 0 regressed, 39 unchanged. The keystroke interceptor sees every key but returns at once when no menu is open; typing latency in a small file is 32.5 → 34.3 ms, within its run-to-run noise (it went the other way in round 2).

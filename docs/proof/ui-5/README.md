# UI round 5: the file tree's right-click menu

The audit's last pass looked at the file tree and the remaining menus:
- Right-clicking a file or folder in the tree did nothing. You couldn't open a
  file next to the current one, start a terminal in a folder, or copy a path.
- List menus (the settings menu) padded shortcuts into the label, so
  "Ctrl+Shift+P" ran past the menu's edge.
- Hover tooltips (tree rows, the settings gear) sat on top of an open menu.

## Files: open, open to the side, copy paths

| Before (round 4) | After |
|---|---|
| ![before](before-file-right-click.png) | ![after](after-file-right-click.png) |
| Nothing happens. | Open · Open to the Side · Open Folder in Terminal · Copy Path · Copy Relative Path. |

"Open to the Side" puts the file in a new group to the right of the current
one, whether or not it is already open:

![open to the side](after-open-to-side.png)

## Folders: expand or collapse, open in terminal

| Before | After |
|---|---|
| ![before](before-folder-right-click.png) | ![after](after-folder-right-click.png) |

"Open in Terminal" starts a shell in that folder:

![terminal in requests/](after-folder-terminal.png)

## List menus show shortcuts in a column

| Before | After |
|---|---|
| ![before](before-settings-menu.png) | ![after](after-settings-menu.png) |

Before, "Ctrl+Shift+P" was cut off and the gear's "Settings" tooltip sat on
the menu. Now list menus use the same shortcut column as the other menus.
Menus are 20 px wider so a label and its shortcut both fit, and the tooltip
stays hidden while the menu is open.

## Change

- `AppView::open_tree_menu` / `tree_menu_items` build the menu. New
  `MenuAction`s: `OpenFile`, `OpenToSide`, `TerminalAt`, `ToggleFolder`.
- `OpenToSide`:
  - If the group shows only the welcome page, the file just opens there.
  - If the file isn't open, it is split off the current group.
  - If it is open in a group with other tabs, it moves to a new group.
- `new_terminal_in(dir)` starts the shell in a given folder.
- `FileTree::element` takes `menu_open` and drops row tooltips while it is
  true. So does the settings gear.
- List-menu rows fill the menu's width (`w_full`, `overflow_hidden`), with the
  label truncated before the shortcut.

## Tests

- Unit: `file_tree_menus_fit_files_and_folders`. It checks the file and
  folder item lists, that a file's terminal starts in its folder, and
  Expand/Collapse following the folder's state.
- New smoke step "tree folder menu → terminal there": right-click `requests/`,
  press Down twice, then Enter, then run `pwd` in the new shell. The shell's
  working directory must be `requests/`. The step fails on round 4 and passes
  here. ![smoke](smoke-tree-menu.png)
- `check.sh`: all checks passed, 0 warnings, 69 tests ×3, smoke 20/20
  ([`smoke-report.md`](smoke-report.md); it was run just before the change was committed as `b6de28e`, so it reads "72f310d + uncommitted changes").

## Speed

[`perf-ab.md`](perf-ab.md), against round 4: 0 improved, 0 regressed, 39 unchanged. This round only adds menu code that runs on a right-click; the largest swings (typing latency in the huge file +10.9 %, opening it −12.7 %) go both ways and are within run-to-run noise.

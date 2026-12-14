# Round 8 proof: new tabs get a name when saved; brackets type cleanly

A navigation audit (F12 and back/forward, symbol in file, Ctrl+1…9, zoom,
sidebar and panel toggles, a palette command, a new tab), each checked by a
marker typed and saved to disk, passed everywhere except the new tab. That
step also showed a typing bug.

Each pair below types the same keys into a new tab (Ctrl+T):

```
def greet(name):⏎return f'hi {name}'
```

then presses Ctrl+S.

## Before

![before](before-ctrl-s-on-new-tab.png)

- Ctrl+S wrote a file literally named `untitled` in the workspace root,
  with no chance to name it. The code comment said "saving names it for
  real".
- The text came out as `return f'hi {name}'}` and a stray `)` on the next
  line. Typing a closing bracket stepped over the auto-inserted one only if
  it came right after the opener, so typing `foo(x)` gave `foo(x))`.

## After

Ctrl+S asks for a path relative to the workspace:

![prompt](after-1-prompt.png)

It refuses names that exist (and empty names, folders, or paths that leave
the workspace), saying why:

![exists](after-2-refuses-existing.png)

`notes/greet.py` + Enter: the file is written (folders are created), the tab
becomes `greet.py`, and the buffer is highlighted as Python. The brackets
are right.

![saved](after-3-saved.png)

Also:
- Save All skips unnamed tabs, which each need a name.
- In the close dialog, Save closes the tab only once it is saved. It used to
  close it even when the save failed.

## Tests

- `typing_a_closing_bracket_steps_over_the_auto_inserted_one`: `foo(x)`,
  `f'{name}'`, `((a, b))`, `a[i](j)`, `{ x: [1, 2] }`, `g(h(1), [2])` type
  as themselves with the caret at the end. A closer nobody inserted, or one
  moved to its own line by Enter, is typed as is.
- `undo_forgets_auto_inserted_closers`.
- `save_as_names_a_new_file_inside_the_workspace`: accepted and refused
  names.
- `renaming_a_buffer_changes_its_language_and_save_target`: symbols appear
  once the buffer is named `.py`; the save goes to the new path.
- `renaming_a_buffer_moves_its_tab_in_every_group`.
- New smoke step "new tab → save as" types `print(len([x]))`, saves it as
  `notes/hello.py`, and checks the file's exact contents and that no
  `untitled` file exists. It fails on main
  ([`smoke-report-main.md`](smoke-report-main.md)) and passes now, 14/14
  ([`smoke-report.md`](smoke-report.md), [screenshot](smoke-save-as.png)).

## Speed

`perf-ab.sh` against main, 5 interleaved runs a side.

The first full run ([`perf-ab-full.md`](perf-ab-full.md)) flagged one
benchmark: `doc.undo_redo_25_groups.big`, 72 → 76 µs (+5.4%). That bench
types no brackets, so the cost was the new bookkeeping in `splice`, run on
every edit even with no auto-inserted closer pending (a char count and an
empty `retain`, ~4 ns per splice). `splice` now skips it when there are none.
The in-process benchmarks rerun after that
([`perf-ab.md`](perf-ab.md)): 0 improved, 0 regressed, 29 unchanged
(`undo_redo` 75 → 71 µs). The GUI metrics in the full run were all
unchanged (`app.key_latency.huge` 63.2 → 61.7 ms).

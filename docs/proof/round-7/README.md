# Round 7 proof: the find bar keeps its keys, and smoke checks check results

## Tab in the find/replace bar

Open find and replace (Ctrl+Alt+F), type `OrderedDict`, press Tab, type
`ODICT`.

**Before:** Tab reached the editor behind the bar and indented line 12 of the
document. Focus stayed in the Find field, so `ODICT` was appended to the query
("OrderedDictODICT", No results), and Enter then had nothing to replace.

![before](before-tab-in-find-bar.png)

**After:** Tab moves to the Replace field, the document is untouched, and
Enter replaces the current match.

![after](after-tab-in-find-bar.png)

Tab was one of many leaks. Every editor binding the text input did not also
claim (Up/Down, PageUp/PageDown, Alt+Up/Down to move lines, Ctrl+/ to toggle
comments, Ctrl+Shift+K to delete a line, Ctrl+Enter, Tab and Shift+Tab, …)
edited the document while the caret was in the find bar. The bar now has its
own key context, `FindBar`, and editor bindings are limited to
`SlateEditor && !FindBar`. A unit test walks every editor binding through
GPUI's own context matching (`depth_of`) and checks that each fires in the
editor and none fires from the find bar's inputs.

New in the bar: Tab / Shift+Tab switch between Find and Replace, and
Shift+Enter goes to the previous match (Enter already went to the next).

## Smoke checks now check results (B11)

| Step | Before | Now |
|---|---|---|
| find and replace | (none) | Ctrl+Alt+F, query, Tab, replacement, Enter, save: exactly one line of the file changed, from `OrderedDict` to `ODICT` |
| find in files | passed if the app was still alive | clicking the hit opens `sessions.py` with the caret on `def merge_setting`; a typed marker must land on that line |
| changes panel | passed if the app was still alive | clicking `sessions.py` opens its diff; the toolbar's ✓ must record it in `.git/git-review/viewed.json` |

The new steps run against main's binary: find and replace fails (the diff
shows the indented line, and no replacement). The other two pass, so the old
"no crash" steps were not hiding a broken feature there.
[`smoke-report-main.md`](smoke-report-main.md) is main,
[`smoke-report.md`](smoke-report.md) is this branch (13/13). The diff the
changes-panel step opens: [`smoke-changes-diff.png`](smoke-changes-diff.png).

## Speed

This round changes key dispatch only. `perf-ab.sh` against main, 5
interleaved runs a side: 0 improved, 0 regressed, 39 unchanged
([`perf-ab.md`](perf-ab.md)).

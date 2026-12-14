# UI round 1: the keyboard goes where you're looking

Three focus bugs found in a UI audit (screenshot tour of every panel), one cause.

## 1. A find opened after dismissing a picker typed into the file

Dismiss the command palette (or Go to Line, Go to Symbol, …) with Escape, press
Ctrl+F, type `def send`:

| Before | After |
|---|---|
| ![before](before-find-after-picker.png) | ![after](after-find-after-picker.png) |
| The find bar opened, but `def send` went into line 1. | The find bar has the query and jumped to the match. |

## 2. Keys typed after closing a tab went nowhere

Open `api.py` next to `sessions.py`, press Ctrl+W, type `# typed after Ctrl+W`:

| Before | After |
|---|---|
| ![before](before-after-close.png) | ![after](after-after-close.png) |
| `sessions.py` is shown, but nothing was typed. | The text goes into `sessions.py`. |

## 3. Hiding the terminal switched the editor area to another tab

Search Results showing, terminal open (left), then Ctrl+J:

| Panel open | Before: Ctrl+J | After: Ctrl+J |
|---|---|---|
| ![open](before-panel-open.png) | ![before](before-panel-hidden.png) | ![after](after-panel-hidden.png) |
| | Jumped to `sessions.py`, behind Search Results. | Search Results stays, with the keyboard in its query. |

## Cause and fix

When whatever had focus went away (a picker closed, a tab closed), `render`
noticed that nothing was focused and queued a request to focus an editor. Requests
are carried out by `render`, but nothing asked for another render, so the request
waited for the next one, often the next key. Keys before it went nowhere (2).
When the next key was Ctrl+F, the late request took the keyboard back from the
find bar that key had just opened (1).

Focus is now given in the same frame (`focus_now`). The request left behind for
a retry remembers what was focused before, so anything focused in the meantime
cancels it. Where focus goes is decided by `Node::focus_target`: the tab that had
it if it is still showing, otherwise what its group shows in its place (never a
tab hidden behind another), otherwise the first group's tab. Hiding the terminal
panel uses the same rule instead of always reactivating the last file (3).

## Tests

- Unit: `focus_returns_to_what_is_showing`. It covers the tab still showing, a
  file behind Search Results, a closed tab and a hidden terminal.
- Smoke, new steps:
  - "picker dismissed → find": Escape out of the palette, Ctrl+F `def send`,
    Escape, then a marker must land on `def send`.
  - "close tab → keys reach the next tab": the marker typed after Ctrl+W must be
    in `sessions.py`.

  Both fail on main and pass here. `check.sh`: all checks passed, 0 warnings,
  59 tests ×3, smoke 16/16 ([`smoke-report.md`](smoke-report.md)).

## Speed

[`perf-ab.md`](perf-ab.md): 0 improved, 0 regressed, 39 unchanged (each change within its run-to-run noise; the change only runs when focus is lost, and the idle checks still show 0 renders and 0 frames).

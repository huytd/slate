# UI round 2: the tab strip follows the active tab

Backlog item U-a, from round 1's audit. With more tabs than fit, the tab strip
never scrolled by itself. The tab of the file you just opened, or picked with
Ctrl+1…9, could sit past the right edge: the file showed, but its tab didn't.

Each row is the tab bar after one step: open 14 files, Ctrl+1, Ctrl+5, Ctrl+W,
open `packages.py`.

| Before (main) | After |
|---|---|
| ![before](before-sequence.png) | ![after](after-sequence.png) |

Before:
- Row 1 shows the first nine tabs. The active one, `help.py`, is off screen.
- Row 5 is the same, with `packages.py` hidden.

After:
- Each step brings the active tab into view.
- A fade marks the edge with tabs hidden past it: the left edge in rows 1 and
  5, the right edge in rows 2–4.

## Change

- Each group's tab strip has a `ScrollHandle`. When the active tab changes, or
  tabs are opened or closed, the strip scrolls the active tab into view, by the
  smallest amount. Otherwise it stays where you scrolled it (wheel or trackpad).
- A 28 px fade, in the window colour, covers each edge with tabs hidden past it.
  It is worked out from the last frame's layout and redrawn after an automatic
  scroll. It draws nothing interactive, so clicks pass through to the tabs.

## Tests

- Unit:
  - `the_tab_strip_follows_the_active_tab`: when to scroll.
  - `tab_strip_overflow_shows_on_the_hidden_side`: which edge fades, from strip
    and tab bounds plus the scroll offset.
- Smoke, new step "many tabs → active tab in view": open 12 more files, then
  count the active tab's highlight colour (`#333331`) in the tab bar. Main:
  0 px, so it fails. Here: ~1500 px. ![smoke](smoke-many-tabs.png)
- `check.sh`: all checks passed, 0 warnings, 61 tests ×3, smoke 17/17
  ([`smoke-report.md`](smoke-report.md)).

## Speed

[`perf-ab.md`](perf-ab.md), against round 1: 0 improved, 0 regressed, 39 unchanged (each change within its run-to-run noise; idle checks still 0 renders and 0 frames).

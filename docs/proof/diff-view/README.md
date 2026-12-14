# Diff view by default, a minimap in the diff view, full-width change bands

Requested changes:
1. Open changed files as a diff, not as an editor with change markers.
2. Give the diff view a minimap.
3. Make change markers on the minimap full-width bands, not small marks
   to its right.

Video (open from Changes, `n`/`p`, click and drag the minimap):
[`diff-view.mp4`](diff-view.mp4).

## 1. Files open as their diff

Open `sessions.py` from the Changes panel, then press `n` twice:

| Before | After |
|---|---|
| ![before](before-open-from-changes-then-n.png) | ![after](after-open-from-changes-then-n.png) |
| An editor with change markers: `n` typed "nn" into line 1. | The diff: `n` went to the next change ("3 of 4 changes"). |

`i`, the toolbar's edit button, or a double-click on a line still switch
to editing the file. Every file opens as its diff, including with `[` / `]`.

This also fixed a focus bug. Opening the review pane asked for keyboard
focus from inside the window's own event handler, where updating the window
fails, so the request was silently dropped and keys went wherever focus had
been (the terminal, in the smoke test). The old default hid this because it
focused an editor through a deferred request. The review pane now uses a
deferred request too, applied in `render`.

## 2. The diff view has a minimap

![diff minimap](after-diff-minimap.png)

It looks and behaves like the editor's: 72 px wide, 2 px rows in syntax
colours, and a viewport slider. Click or drag to scroll. Added rows show as
green bands and deleted rows as red bands across its full width. Long code
lines are clipped at the minimap instead of painting over it.

## 3. Change bands across the editor's minimap

| Before | After |
|---|---|
| ![before](before-editor.png) | ![after](after-editor.png) |

The editor's minimap showed no change markers at all. The marks people saw
were the 3 px ticks on the scrollbar next to it. Changed lines now show
across the minimap's full width: added lines in green, modified lines in
yellow, and a red line where lines were deleted. The scrollbar ticks stay,
because they cover the whole file when it is longer than the minimap.

Zoomed in 3× (left before, right after), same file: one modified line near
the top, an added block in the middle, a deletion near the bottom.

![zoom](minimap-zoom-before-after.png)

## Tests

- `change_markers_span_the_full_width_of_the_minimap`: each kind of
  marker's quad starts at the minimap's left edge and is exactly as wide as
  the minimap.
- `diff_minimap_marks_added_and_deleted_rows_across_its_width`.
- `minimap_scrolls_with_the_view_and_clicks_centre_the_line`: the window
  maths now shared by both minimaps (top, bottom, middle, overscroll; a click
  centres the clicked line; clamping).
- Smoke step "changes panel → diff": press `v` in the freshly opened file.
  That marks it viewed only if the diff opened and holds the keyboard.
  Main fails it (`v` is typed into the file); this branch passes, 14/14
  ([`smoke-report.md`](smoke-report.md)).

## Speed

`perf-ab.sh` against main, 5 interleaved runs a side
([`perf-ab.md`](perf-ab.md), raw: [`diffview.json`](diffview.json)): 0 improved,
0 regressed, 39 unchanged. `doc.keystroke_frame_minimap.huge`, the editor
frame with the minimap on (which now draws change bands), is 2.25 → 2.29 ms,
within noise. (The table labels the new side `01fec90`, the merge of this
branch. It was built from the identical tree before the merge.)

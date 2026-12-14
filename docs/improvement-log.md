# Improvement log

One entry per round of the loop in [IMPROVING.md](IMPROVING.md), newest
first, then the backlog. Numbers come from `scripts/dev/perf.sh` on the
machine named in each entry. Compare entries from the same machine only.

## Requested: markdown view mode, with Mermaid

Proof: [`proof/markdown-view/`](proof/markdown-view/).

**Change.**
- Ctrl+Shift+V (⇧⌘V), the tab-bar eye button or "Markdown: Toggle Preview"
  switches a `.md` tab between source and a rendered view, in place.
- `src/markdown.rs` parses with pulldown-cmark into a flat list of blocks,
  each with its source line.
- The view is a virtualized GPUI list: headings, inline styles, links,
  lists and task lists, quotes, coloured code, tables and local images.
- ```` ```mermaid ```` fences are drawn natively (mermaid-rs-renderer → SVG →
  GPUI), themed light or dark and cached by source.
- Keeping your place:
  - The view opens at the caret's block.
  - Double-click goes back to the source at a block's line.
  - Links open files, headings and URLs.
  - Keys typed in the view never reach the source.
- On Linux, prose uses an installed sans font with real bold and italic
  faces.

**Tests.**
- Eight unit tests.
- The keymap test now also covers this command's shortcut, and caught that
  a scoped binding showed no key in the palette.
- A new smoke step: typing in the view doesn't edit the file, and
  double-click lands on source line 30. It fails on main and passes now.
- Smoke 21/21.

**Results.** [`perf-ab.md`](proof/markdown-view/perf-ab.md), against main: 0 improved, 0 regressed, 42 unchanged. The view only does work while it is open. New benchmarks on naga's 55 KB CHANGELOG.md (747 blocks): parsing takes 0.54 ms; opening the view, which parses and colours every code block, takes 0.52 ms. Rendering one Mermaid diagram takes 0.1–1 ms, plus about 35 ms the first time, while the renderer loads fonts. Diagrams are cached, so later renders reuse them.

## UI round 5: the file tree's right-click menu

Proof: [`proof/ui-5/`](proof/ui-5/).

**Audit.**
- Right-clicking in the file tree did nothing: no open to the side, no
  terminal in a folder, no copy path.
- List menus padded shortcuts into labels.
- Tree-row and gear tooltips covered open menus.

**Change.**
- Tree menu for files: Open, Open to the Side, Open Folder in Terminal,
  Copy Path, Copy Relative Path.
- Tree menu for folders: Expand/Collapse, Open in Terminal, Copy Path, Copy
  Relative Path.
- Open to the Side always splits, even when the file isn't open yet.
- `new_terminal_in(dir)`.
- List menus get the shortcut column, and menus are 20 px wider.
- No tree or gear tooltips while a menu is open.

**Tests.** One unit test (menu items and actions). A new smoke step opens a
terminal from a folder's menu and checks the shell's cwd: it fails on round 4
and passes now. Smoke 20/20.

**Results.** 0 improved, 0 regressed, 39 unchanged. This round only adds menu code that runs on a right-click; the largest swings (typing latency in the huge file +10.9 %, opening it −12.7 %) go both ways and are within run-to-run noise.

## UI round 4: context menus

Proof: [`proof/ui-4/`](proof/ui-4/).

**Audit.**
- No right-click menu in the editor.
- Menus opened at the pointer even at the window's edges, so they ran off
  it.
- Menus ignored the keyboard, and Up/Enter edited the file underneath.
- Shortcuts were padded into labels.
- A tab's tooltip covered its own menu.

**Change.**
- Editor menu: Cut/Copy/Paste, Go to Definition, Find References, Toggle
  Comment, Select All, with the editor's shortcuts.
- `menu_origin` flips the menu left of or above the pointer when it doesn't
  fit.
- A keystroke interceptor gives an open menu Escape/Up/Down/Enter before key
  bindings. A key-down listener is too late in GPUI: bindings dispatch
  first.
- Shortcuts are in a right-aligned column.
- No tab tooltips while a menu is open.

**Tests.** Four unit tests (placement, arrow keys, shortcut column, editor
keys). A new smoke step toggles a comment through the menu with the
keyboard: it fails on round 3 and passes now. Smoke 19/19.

**Results.** 0 improved, 0 regressed, 39 unchanged. The keystroke interceptor sees every key but returns at once when no menu is open; typing latency in a small file is 32.5 → 34.3 ms, within its run-to-run noise (it went the other way in round 2).

## UI round 3: find-in-files results read like code

Proof: [`proof/ui-3/`](proof/ui-3/).

**Problem (backlog U-b).** Result lines lost their indentation and colours,
so a match's surrounding structure was unreadable. Files also came in a
different order each run (ripgrep searches in parallel).

**Change.**
- Each result block keeps its indentation, minus the indent all its lines
  share (`block_dedent`).
- Each block is highlighted with its file's syntax, once, when it scrolls
  into view, and cached per result set. `hit_runs` merges the syntax runs
  with the match spans.
- Results are sorted by path in `expand_context`.

**Tests.** Unit tests for the dedent, run merging and path order. A new
smoke step clicks the third row of a two-file search and expects
`models.py:772`. Smoke 18/18.

**Results.** 0 improved, 0 regressed, 39 unchanged. Project search (`search.project_common_word`, which now also sorts its results) went 79.3 → 81.8 ms, within noise. Drawing results is not in the benchmarks; blocks are highlighted only as they scroll into view, once.

## UI round 2: the tab strip follows the active tab

Proof: [`proof/ui-2/`](proof/ui-2/).

**Problem (backlog U-a).** With more tabs than fit, the tab strip never
scrolled by itself. The tab of a file just opened, or picked with Ctrl+1…9,
could be past the right edge, with nothing showing there were more tabs.

**Change.**
- A `ScrollHandle` per group's strip. The active tab is scrolled into view
  when it changes or tabs are opened or closed (`tab_strip_should_scroll`);
  otherwise the user's own scrolling is left alone.
- A fade marks each edge with tabs hidden past it (`tab_overflow`, from the
  last frame's layout; one extra frame after an automatic scroll).

**Tests.** Unit tests for both helpers. A new smoke step opens 12 more files
and counts the active tab's highlight in the tab bar: 0 px on main (fails),
~1500 px now. Smoke 17/17.

**Results.** 0 improved, 0 regressed, 39 unchanged (each change within its run-to-run noise; idle checks still 0 renders and 0 frames).

## UI round 1: the keyboard goes where you're looking

Proof: [`proof/ui-1/`](proof/ui-1/).

**Audit.** A screenshot tour of every panel and picker (the start of five
UI/UX rounds) turned up three focus bugs with one cause:
- Dismissing a picker with Escape, then pressing Ctrl+F, typed the query
  into the file.
- Keys typed right after Ctrl+W were lost.
- Hiding the terminal (Ctrl+J) switched the editor area from Search
  Results to a file tab behind it.

**Cause.** When the focused element went away, `render` queued a focus
request. Nothing asked for another render, so the request waited for the
next one, often the next key. It dropped keys until then, and stole focus
from a find bar that key had opened.

**Change.**
- `focus_now` focuses in the same frame. The retry request it leaves keeps
  the focus from before, so focusing something else in between cancels it.
- `Node::focus_target` picks the tab that gets focus: the one that had it if
  it is showing, else what its group shows (never a hidden tab), else the
  first group's. Hiding the panel uses it too.

**Tests.** Unit `focus_returns_to_what_is_showing`. Two new smoke steps
("picker dismissed → find", "close tab → keys reach the next tab") fail on
main and pass now. Smoke 16/16.

**Results.** 0 improved, 0 regressed, 39 unchanged (each change within its run-to-run noise; the change only runs when focus is lost, and the idle checks still show 0 renders and 0 frames).

## Requested: diff view by default; minimaps show changes

Proof: [`proof/diff-view/`](proof/diff-view/).

**Request.** Open changed files as a diff instead of an editor with change
markers, give the diff view a minimap, and show changes on the minimap as
full-width bands, not small marks beside it.

**Change.**
- The review pane opens files as their diff (with `[` / `]` too); `i`, the
  toolbar or a double-click switch to editing.
- Review focus requests are applied in `render`. They were made from the
  window's own event handlers, where updating the window fails, so they
  were dropped and `n`/`p`/`v` went wherever focus had been. The old
  default hid this by focusing an editor through a deferred request.
- The diff view has the editor's minimap (2 px rows in syntax colours,
  slider, click/drag to scroll), with added and deleted rows as full-width
  bands. Code is clipped at it.
- The editor's minimap draws changed lines across its full width (it drew
  none before; the marks were the scrollbar's 3 px ticks): green added,
  yellow modified, a red line for deletions.
- The minimap's geometry and drawing are shared helpers in `editor.rs`.

**Tests.** Band quads span the minimap's full width (editor and diff);
minimap window and click-to-scroll maths. The smoke step now presses `v`
in the freshly opened diff, and the file must be marked viewed. It fails
on main (`v` is typed into the file) and passes now (14/14).

**Results.** Perf A/B against main: 0 improved, 0 regressed, 39 unchanged; the
minimap keystroke frame is 2.25 → 2.29 ms, within noise. Smoke 14/14.

## Round 8: new tabs get a name when saved; brackets type cleanly

Proof: [`proof/round-8/`](proof/round-8/).

**Problem.** A navigation audit (F12 and back/forward, symbol in file,
Ctrl+1…9, zoom, sidebar and panel toggles, a palette command, a new tab),
each checked by a marker saved to disk, passed everywhere except the new
tab. Ctrl+S on a Ctrl+T tab wrote a file literally named `untitled` in the
workspace root. The text typed into it also showed a typing bug: a closing
bracket stepped over the auto-inserted one only if it came right after the
opener, so `foo(x)` became `foo(x))` and `{name}` became `{name}}`. That is
most function calls typed, in every file.

**Change.**
- Saving a never-saved tab asks for a path relative to the workspace (a
  palette mode). Names that exist, are empty, end in `/` or leave the
  workspace are refused with a reason. Enter moves the buffer, its tab and
  its history entries to the new path, then writes it, creating folders.
  Its highlighting and symbols follow the new extension (`Doc::rename`).
- Save All skips unnamed tabs. The close dialog's Save closes the tab only
  once the save succeeded.
- `Doc` keeps the positions of the closers it auto-inserted and shifts them
  in `splice`, the one place text changes. Typing a closer right before one
  of them steps over it.

**Tests.** Bracket typing (six nested and mixed cases, plus closers that
must not be stepped over), undo dropping auto-inserted closers, the Save As
name rules, renaming a buffer (symbols and save path follow), retargeting a
tab in every group. New smoke step: a new tab gets `print(len([x]))`, is
saved as `notes/hello.py`, and the file must hold exactly that text, with
no `untitled` file. It fails on main and passes now (14/14).

**Results.** Smoke 14/14. `perf-ab.sh` against main flagged
`doc.undo_redo_25_groups.big` +5.4% (72 → 76 µs): the closer bookkeeping
ran in `splice` on every edit even with nothing pending. Skipping it then
made the in-process rerun 0 improved, 0 regressed, 29 unchanged; the GUI
metrics were unchanged in the full run
([`proof/round-8/`](proof/round-8/)).

## Round 7: the find bar keeps its keys; smoke checks check results

Proof: [`proof/round-7/`](proof/round-7/).

**Problem.** A UI audit (every editor command driven with xdotool, checked by
its effect on disk) found that in find and replace (Ctrl+Alt+F), Tab indented
the document instead of moving to the Replace field. Focus stayed in Find, so
the replacement text was appended to the query. It was not just Tab: every
editor binding that the text input did not also claim (Up/Down, PageUp/Down,
Alt+Up/Down, Ctrl+/, Ctrl+Shift+K, Ctrl+Enter, Shift+Tab, …) edited the
document from the find bar, because the editor's `SlateEditor` key context
encloses the bar. Separately (B11), the smoke steps for find in files and the
changes panel passed as long as the app had not crashed.

**Change.**
- The find bar has its own key context, `FindBar`; editor bindings are
  limited to `SlateEditor && !FindBar`. In the bar, Tab / Shift+Tab switch
  between Find and Replace and Shift+Enter goes to the previous match.
- Smoke: a new find-and-replace step (exactly one line may change, from the
  query to the replacement); find in files clicks the hit and checks a typed
  marker lands on the matched line; the changes panel opens a file's diff and
  checks that its ✓ is persisted to `.git/git-review/viewed.json`.

**Tests.**
- `editor_keys_do_not_reach_the_document_from_the_find_bar` runs every editor
  binding through GPUI's own context matching (`depth_of`): each fires in the
  editor, none from the find bar's inputs; Tab, Shift+Tab and Shift+Enter do
  fire there. A first version evaluated each prefix of the context stack on
  its own, which is not what GPUI does (`!FindBar` is checked against the whole
  stack), and failed on code that works.
- The find-and-replace smoke step fails on main (indented line, no
  replacement) and passes now. The two hardened steps pass on both, so they
  were not hiding a broken feature.

**Results.** Smoke 13/13. `perf-ab.sh` against main, 5 interleaved runs a
side: 0 improved, 0 regressed, 39 unchanged
([`proof/round-7/perf-ab.md`](proof/round-7/perf-ab.md)). Key dispatch
checks one more context predicate per binding, which does not show up.

## Round 6: find in file works, and keeps up in huge files

Proof: [`proof/round-6/`](proof/round-6/).

**Problem.** Find in file (Ctrl+F / ⌘F) showed "No results" for any query.
The query lives in the find bar's text input, but nothing copied it into
`doc.find.query`, which is what the editor searches for. The smoke test only
checked that the separate project search did not crash, so nobody noticed.
Closing the bar with Escape also left nothing focused, so typing afterwards
went nowhere. And had find worked, it would have stalled the 125k-line file:
`find_all` runs in paint after every edit and every query key, and took
~125 ms there (B10). It allocated a `Vec<char>` for every line.

**Change.**
- The input's `Changed` event stores the query. Closing the bar returns focus
  to the text.
- The match list stops at 20,000. While typing a query, a prefix like "c"
  filled it with matches above the caret, so find jumped to the top of the
  file. If the list is cut off before the caret, it now starts at the caret's
  line (`find_matches`).
- Project search says "1 match in 1 file", not "1 matches in 1 files".
- `find_all` searches the text as bytes with `memchr::memmem`, in 64 KB
  blocks. That is exact whenever the needle has no line break (a match
  cannot span lines), for case-sensitive search, and for an ASCII needle
  searched case-insensitively. The one exception is text containing the two
  non-ASCII chars whose lowercase is an ASCII letter (K KELVIN SIGN, İ).
  Everything else goes line by line, still without per-line allocation
  except for those lines.

**Tests.**
- New smoke step "find in file": find `def mount`, Escape, type a marker; the
  marker must land on that line. It fails on the old build and passes now.
- `find_matches` keeps the next match after the caret when the list is cut
  off; the search summary's plurals.
- `find_all` is checked against the old implementation (kept in the test as
  the reference) on random mixed text: ASCII, accents, CJK, emoji, CRLF, the
  two odd-folding chars, needles with a newline, limits, and block sizes down
  to 1 byte so block edges fall inside matches and chars. Three mutations
  were checked to fail it: byte offsets used as char offsets, the K/İ
  guard removed, and no carry between blocks.

**Results.** `perf-ab.sh` against the benchmark commit (find already fixed,
old `find_all`), 5 interleaved runs a side:

| Metric | Before | After |
|---|---:|---:|
| `app.find_latency.huge` (typing with the find bar open) | 256 ms | 97 ms |
| `doc.find_all.huge` | 121 ms | 4.8 ms |
| `doc.find_all_rare.huge` (whole-file scan) | 115 ms | 4.0 ms |

Typing with the bar open now costs what it does with the bar closed
(`app.key_latency.huge` ≈ 100 ms). One flag on untouched code:
`palette.fuzzy_files_typing` +6% (0.70 → 0.74 ms); the binary's layout
changed, the matcher did not.

## Round 5: highlighting stops where an edit stops mattering

Proof: [`proof/round-5/`](proof/round-5/).

**Problem.** After every edit, background highlighting re-parsed from the
edit to the end of the file (B6), in 4 ms slices, one per frame. Typing a line
in the middle of a 12k-line file kept the editor drawing frames for seconds
afterwards and used most of a CPU core. In a 125k-line file, one key in the
middle re-parsed ~62k lines.

**Cause.** `HlCache::edited` threw away every parser checkpoint below the edit.

**Change.** Checkpoints below an edit now move with their text into a
`pending` list. When the walk from the edit reaches one whose parser state is
identical, the edit's effect has ended. Every line after it that came from the
same earlier walk is still right, so it turns fresh without being parsed
again, and that walk's checkpoints are adopted. Walks are numbered so a line
is only revived by a checkpoint from the walk that produced it. Without that,
an edit landing while background work was part-way through the previous one
could revive lines that no longer match (a test catches this). A walk that
continues from a checkpoint keeps its number only if no edit came since that
walk began.

**Tests.**
- New: typing, Enter and deleting lines mid-file each cost ≤ 3 checkpoint
  chunks (192 lines) of background work, and the result equals a fresh
  highlight. An unclosed raw string still re-parses everything below it.
- New: edits that land while background work is part-way through, checked
  against a fresh highlight after each one.
- The random-edit test now interrupts background work at random points.
- Two mutations were checked to fail the tests: disabling the state match,
  and reviving lines from any walk.

**Results.** `perf-ab.sh` against the benchmark commit, 5 interleaved runs a side:

| Metric | Before | After |
|---|---:|---:|
| `syntax.settle_lines_after_key.huge` | 62,187 lines | 64 lines |
| `syntax.settle_after_key.huge` | 3,722 ms | 6.1 ms |
| `app.settle_frames.big` (5 s after typing) | 42 | 0 |
| `app.settle_cpu.big` | 61% | 1.2% |

Nothing regressed. Screenshots show highlighting is still exact when an edit
does change everything below it (an unclosed raw string), and the before and
after builds render pixel-identical editors.

**Harness fix.** The first A/B run of this round compared the base build with
itself. `perf-ab.sh` built both sides into one cargo target dir, and since
cargo judges freshness by mtime (the base worktree's files are newer), the
working tree's build was taken as up to date. Each side now gets its own
target dir, and the script aborts if different sources build identical
binaries. Round 4's A/A run is unaffected: its two sides were the same code.

## Round 4: a before/after comparison that survives a noisy machine

Proof: [`proof/round-4/`](proof/round-4/).

**Problem.** `perf-compare.py` on two `perf.sh` runs reported noise as change
(B9). Round 2 touched no measured code, yet 12 of 30 metrics came out
"improved" or "regressed". Round 3 flagged three benchmarks of untouched code.
Every verdict needed hand-waving.

**Change.** New `scripts/dev/perf-ab.sh BASE_REV`: builds the base commit (in a
worktree) and the working tree, then runs both sides' benchmarks and app
metrics interleaved (base, new, new, base, ...) for 5 rounds, so drift in the
VM's speed hits both alike. `perf-compare.py` reads its per-run medians and
calls a metric changed only if the medians differ by the threshold (5%
in-process, 10% `app.*`, and ≥ 0.5 points for CPU %) *and* every run on one
side beats every run on the other. With fewer than 5 runs a side it never
calls a change. `check.sh` runs the comparison's unit tests. IMPROVING.md
step 5 now uses `perf-ab.sh`; new benchmarks go in a separate commit first,
so the base side has them too.

**Tests.** `scripts/dev/test_perf_compare.py` (9 cases, including the
3-run and CPU-tick false alarms seen in the A/A runs below).

**Results.** Comparisons of identical code (anything but ≈ is a false alarm):

| Method | Flagged |
|---|---:|
| Two `perf.sh` runs (round 2) | 12 of 30 |
| `perf-ab.sh`, 3 runs a side, first rule | 3 of 32 |
| `perf-ab.sh`, 5 runs a side, final rule (byte-identical binaries) | 1 of 32 |

Three runs a side were not enough: complete separation happens by chance 1
time in 10 per metric, which matches the 3 of 32. Five makes it 1 in 126. The
remaining flag (`doc.find_all.huge`, +7%) is noise between processes. A full
A/B now takes ~25 minutes.

## Round 3: no repaints while idle

Proof: [`proof/round-3/`](proof/round-3/).

**Problem.** Idle on the Welcome page, slate used 5.2% CPU (B4). A new
`app render` trace showed one full re-render per second, and one editor
frame per second with a file open.

**Cause.** The 100 ms ticker marks the app changed after its once-a-second
disk check, whether or not any file was reloaded (`AppView::tick`).

**Change.** The tick re-renders only when something it checks changed. Two
pieces of UI relied on the stray repaint, so the tick now drives them
explicitly: the save toast's fade (its last 0.6 s) and the terminal tab's
busy dot (off 1.2 s after the last output, now `TERM_BUSY_FOR`).

**Tests.** New metrics `app.idle_renders` and `app.idle_frames.editor`
(counts over 5 s idle, from the trace; far steadier than CPU %), and a smoke
step that fails if the Welcome page re-renders more than once in 3 s idle.
Screenshots confirm the toast and the busy dot still clear.

**Results.**

| Metric | Before | After |
|---|---:|---:|
| `app.idle_renders` (5 s) | 5 | 0 |
| `app.idle_frames.editor` (5 s) | 5 | 0 |
| `app.idle_cpu` | 5.2% | 1.0% |

Three in-process benchmarks of untouched code were flagged slower
(`syntax.load_set`, `doc.find_all.huge`, `symbols.index_workspace`): noise,
like round 2's A/A run. See B9.

## Round 2: shortcut labels that match the keymap

Proof: [`proof/round-2/`](proof/round-2/).

**Problem.** Every shortcut label was hand-written (palette, welcome chips,
menus, tooltips, the README) and had drifted from the keymap. The Welcome page
offered "⌘T Symbols", but ⌘T opens a new tab (symbols are ⇧⌘R). On Linux the
palette showed Go Back/Forward as Ctrl+- / Ctrl+Shift+-, but they are bound to
Alt+← / Alt+→. The "⌃` Terminal" chip ran *New Terminal*, which is ⌃⇧`.

**Change.** `keymap(mac)` builds the GPUI bindings and records each one's spec.
`shortcut(command)` formats the first app-level binding of the command's action
for the platform (Apple glyph order ⇧⌘R on macOS, Ctrl+Shift+R elsewhere).
Every label now comes from it, so it cannot drift. The welcome chips are
(label, command) pairs; the Terminal chip runs Focus Terminal (⌃`), which opens
one if none exists. The README table is corrected.

**Tests.** Label formatting on both platforms; every palette command with an
action has a shortcut on both platforms; the three regressions above are pinned;
every welcome chip names a known command with a shortcut. New
`scripts/dev/ui-shots.sh` screenshots the Welcome page and palettes.

**Results.** UI-only change; `check.sh` passes and no performance metric
regressed (table in the PR).

## Round 1: typing in large files

Machine: Intel Xeon @ 2.80GHz × 4 (cloud VM), Xvfb + lavapipe. Proof:
[`proof/round-1/`](proof/round-1/).

**Problem.** In a 125k-line file, a key took 1.16 s to reach the screen
(`app.key_latency.huge`). With continuous typing at 80 ms per key, the old
build drew nothing at all until 12 s after the last key.

**Causes found** (profiler, then the new `slate::frame` trace):

1. Per-keystroke whole-file passes on the UI thread: outline symbols, bracket
   depths, longest line, dirty check (`doc.keystroke_frame.huge` 270 ms).
2. One scrollbar git marker quad per changed line: 127k quads per frame in an
   untracked big file.
3. The IME handler copied the whole document into a `String` several times
   per key and scanned it from the start for UTF-16 offsets (12.8 ms per key).
4. After an edit, the minimap re-highlighted its ~460 lines on every key, and
   the viewport re-highlighted from the previous 64-line checkpoint, or 200
   lines of approximate lead-in when no checkpoint was near (40–60 ms + 20 ms).
   Frames took longer than the gap between keys, so the event loop never went
   idle long enough to present one.

**Changes.**

- `Doc` keeps per-line caches (lengths, symbols, bracket depths) updated in
  the one place text changes (`splice`); bracket depths extend lazily.
- Scrollbar markers are merged into runs per pixel row (`scrollbar_mark_runs`).
- IME offsets use the rope's O(log n) UTF-16 index.
- `HlCache` keeps line tokens in a vector that edits splice, so tokens move
  with their lines and are only marked stale. The viewport re-highlights from
  the first stale line, starting at a parser state saved for the edited line.
  The minimap shows stale tokens until background work refreshes them.

**Tests added.** Random-edit equivalence for the line caches (12 seeds × 160
ops + undo/redo) and for the highlighter (incremental vs from-scratch, viewport
and after background work), stale-token shifting, the walk length per key
(near and far from checkpoints), Doc-level highlighting through undo/redo, IME
offsets vs the old string conversions, marker run coverage. Smoke: edit and
save at line 100,000 of a 125k-line file.

**Results** (median, baseline → after):

| Metric | Before | After |
|---|---:|---:|
| `app.key_latency.huge` | 1,157 ms | 115 ms |
| `app.key_latency.small` | 102 ms | 62 ms |
| typing demo: screen caught up after last key | 12.1 s | 0.37 s |
| `doc.keystroke_frame_minimap.huge` | 292 ms | 2.97 ms |
| `doc.keystroke_frame.huge` | 270 ms | 2.85 ms |
| `editor.ime_per_key.huge` | 12.8 ms | 2 µs |
| `doc.symbols_rescan.huge` | 146 ms | 0.51 ms |

`doc.undo_redo_25_groups.big` measured 97 → 101–107 µs across five runs; the
undo path is unchanged apart from one emptiness check, so this is within VM
noise for a 0.1 ms benchmark. Full table: [`proof/round-1/perf-compare.md`](proof/round-1/perf-compare.md).

## Round 0: harness

Made slate build, run and test on Linux (GPUI `x11`/`wayland` features,
libghostty-vt from source, a PTY exit/output race that failed one test about
half the time), and added the loop: `check.sh`, `perf.sh` with a pinned corpus,
`perf-compare.py`, the GUI smoke test and key-latency probe.

## Backlog

Candidates found while working. Pick from here, and add to it.

| # | Area | Item | Evidence |
|---|---|---|---|
| B3 | perf | Fuzzy symbol picker (⌘⇧R) re-scores the full symbol list on every keystroke (~40k symbols in the corpus), even when the new query extends the previous one. | `palette.fuzzy_symbols_typing` |
| B5 | dx | No logger was installed, so GPUI's `detach_and_log_err` swallowed errors silently (this hid the Linux "no window" bug). Fixed in round 0 with env_logger; consider a log file for GUI launches. | round 0 |
| B7 | perf | Scrollbar marker runs are recomputed every frame (~3.7 ms for 124k markers); cache them by the marks' `Arc` and the scrollbar height. | frame trace `rest` phase in the huge untracked file |
| B8 | perf | After jumping deep into a huge file, highlighting stays approximate until background work reaches it from the top (estimated ~45 s for line 60k at one 64-line chunk per frame); checkpoint work could start near the viewport instead of from the top. | `HlCache::get` approximate path |

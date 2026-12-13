# Round 6 proof: find in file works, and keeps up in huge files

## Find works again

Searching `callback_ran` with the caret on line 60,000 of a 125k-line file
(the word appears a few lines below):

**Before:** "No results". The query never reached the search.

![before](find-before.png)

**After:** the next match after the caret is selected ("80 of 170"), with
the others highlighted.

![after](find-after.png)

The new smoke step finds `def mount`, presses Escape and types a marker,
which must land on that line ([screenshot](smoke-find.png)). It fails on the
old build, where the search finds nothing and Escape leaves nothing focused,
and passes now. Smoke report, 12/12: [`smoke-report.md`](smoke-report.md).

Project search now reads "1 match in 1 file" (it said "1 matches in 1 files"):

![search summary](search-summary.png)

## Speed

`perf-ab.sh` against the benchmark commit (find already fixed, old
`find_all`), 5 interleaved runs a side. Full table: [`perf-ab.md`](perf-ab.md).

| Metric | Before | After |
|---|---:|---:|
| `app.find_latency.huge` (key → pixels, typing with the find bar open) | 256 ms | 97 ms |
| `doc.find_all.huge` | 121 ms | 4.8 ms |
| `doc.find_all_case.huge` | 117 ms | 4.6 ms |
| `doc.find_all_rare.huge` (whole-file scan, the per-edit cost) | 115 ms | 4.0 ms |

With the bar open, typing now costs what it costs with the bar closed
(`app.key_latency.huge`: 103 ms).

One flag on untouched code: `palette.fuzzy_files_typing` +6.1% (0.70 → 0.74
ms, separated runs). The fuzzy matcher did not change, but the binary did
(memchr linked in, `doc.rs` grew), so code layout is the likely cause; it is
40 µs.

The caret-relative match list (`find_matches`) came after the A/B run. It only
searches a second time when the list is cut off at 20,000 matches before the
caret.

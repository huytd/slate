# Round 5 proof: highlighting stops where an edit stops mattering

## Frames after typing

A line typed at line 6000 of a 12k-line Rust file whose highlighting had
finished. Every editor frame is logged with `RUST_LOG=slate::frame=debug`.

![Editor frames per 0.5 s after typing](frames-after-typing.png)

| | Before | After |
|---|---:|---:|
| Editor frames, first 6 s | 72 | 10 (one per key) |
| Last frame | 3.5 s after the first key | while typing |

Before the change, background highlighting re-parsed the ~6,000 lines below
the edit, 4 ms a frame, for about three seconds. After it, the walk from the
edit matches a pre-edit checkpoint within a few dozen lines and stops.
(`settle-trace.sh` and `chart.py` produced this chart.)

## Still exact

Typing `let s = r#"` opens a raw string, so everything below turns
string-coloured. Deleting it brings the colours back:

| Raw string open | Deleted again |
|---|---|
| ![open](raw-string-open.png) | ![closed](after-closing.png) |

The before and after builds' editor areas are pixel-identical in all three
states (after typing, string open, string deleted): `compare -metric AE`
reports 0 differing pixels.

## A/B table

[`perf-ab.md`](perf-ab.md) has the full table, from `perf-ab.sh` against the
benchmark commit with 5 interleaved runs a side ([raw runs](perf-ab.json)):

| Metric | Before | After |
|---|---:|---:|
| `syntax.settle_lines_after_key.huge` (lines parsed after 1 key, 125k-line file) | 62,187 | 64 |
| `syntax.settle_after_key.huge` | 3,722 ms | 6.1 ms |
| `app.settle_frames.big` (frames in the 5 s after typing) | 42 | 0 |
| `app.settle_cpu.big` (CPU over those 5 s) | 61% | 1.2% |

No metric regressed. Smoke test: [`smoke-report.md`](smoke-report.md), 11/11.

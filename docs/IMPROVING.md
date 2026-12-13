# Continuous improvement loop

Every change to slate goes through one **round** of this loop. The scripts in
`scripts/dev/` make each step one command, and they run headless on Linux
(CI boxes, cloud sessions) as well as on a desktop.

```
 baseline ──► pick & plan ──► tests first ──► implement ──► verify ──► PR with proof ──► log
    ▲                                                                                  │
    └──────────────────────────────────────────────────────────────────────────────────┘
```

## 0. One-time setup (Linux)

```bash
scripts/dev/setup-linux.sh      # apt deps, current Rust, builds libghostty-vt (~5 min, once)
source scripts/dev/env.sh       # points cargo at libghostty-vt; needed in every shell
```

On macOS `cargo build` works out of the box (build.rs downloads libghostty-vt).
The GUI scripts (`smoke.sh`, `gui-metrics.sh`) need Linux and Xvfb.

## 1. Baseline: is everything working, and how fast is it?

On a clean tree at the commit you are starting from:

```bash
scripts/dev/check.sh                 # build + unit tests x3 + GUI smoke test
scripts/dev/perf.sh baseline         # -> target/perf/baseline.json
```

Do not start changing code until `check.sh` passes. If it doesn't, fixing it
*is* the round.

## 2. Pick one area and write a plan

Pick **one** item, preferably from the backlog in
[`improvement-log.md`](improvement-log.md), using the baseline numbers and the
smoke screenshots. Write a short plan in the PR description draft:

- **Problem**: what is slow, broken or awkward, with the baseline number or a screenshot.
- **Hypothesis**: why, with file:line references.
- **Change**: what you will do, and what you won't (keep the scope to one area).
- **Success criteria**: which metrics should move, by roughly how much, and
  which user-visible behaviour should change. Everything else must not regress.

## 3. Tests first

Before touching the implementation, add tests that pin down the behaviour you
are about to change:

- **Correctness**: unit tests next to the code (`#[cfg(test)] mod tests`). For
  caches or incremental algorithms, add an *equivalence* test: the fast path
  must produce exactly what the slow path produced, across edits, undo/redo
  and boundaries.
- **Performance**: if no benchmark in `src/perf.rs` measures the thing, add
  one, and run it on the *old* code so the baseline has it too.
- **Usability**: if a flow changes, add or adjust a step in
  `scripts/dev/smoke.sh`, checked by an observable effect (file contents,
  process state), not just a screenshot.

## 4. Implement

Keep the diff focused. Run `cargo test` often.

## 5. Verify

```bash
scripts/dev/check.sh --out target/smoke/after      # must pass
scripts/dev/perf.sh after
scripts/dev/perf-compare.py target/perf/baseline.json target/perf/after.json
```

Done means all of these hold:

- the target metrics improved (✅ in the compare table), and nothing regressed (no ❌);
- all unit tests and smoke steps pass, including the new ones;
- the screenshots or video show the user-visible change.

If a metric regressed, fix it or explain the trade-off explicitly in the PR.

## 6. PR with proof

One PR per round, from a `claude/…` branch. The description contains:

1. the plan from step 2;
2. the `perf-compare.py` table (baseline vs after);
3. the smoke report (`target/smoke/after/report.md`) plus screenshots or the
   `smoke.mp4` video, and before/after screenshots for UI changes.

Commit screenshots and video under `docs/proof/<round>/` so they render in the PR.

## 7. Log it

Append the round to [`improvement-log.md`](improvement-log.md): what changed,
the headline numbers, and new backlog items found along the way.

## Tools for finding out *why*

- **Frame trace.** `RUST_LOG=slate::frame=debug target/release/slate DIR`
  logs every editor prepaint with a phase breakdown (prepare / lines /
  minimap / rest, quad count) and every text input, with millisecond
  timestamps. If frames take longer than the gap between keys, the app falls
  behind and the event loop never idles long enough to present a frame.
- **Key-to-pixels latency.** `scripts/dev/keylatency.py` (used by
  `gui-metrics.sh`) sends single keys with gaps between them; it does not
  show backlog under continuous typing. For that, use the demo below.
- **Typing demo.** `scripts/dev/demo-typing.sh BIN OUT.mp4 LABEL` types at
  80 ms per key into line 60,000 of a 125k-line file and records it, then
  prints how long after the last key the screen caught up. Record the new
  build first, then the old one with `SETTLE_REF=<new>-line.png`: a stalled
  app also looks "unchanged", so without the reference it would stop early.
- **Profiler.** `perf record -g --call-graph dwarf -p $(pgrep slate)` against
  a build with symbols (`CARGO_PROFILE_RELEASE_STRIP=false
  CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release
  --target-dir target/prof`). DWARF reports are slow; keep recordings short.

## Notes on measuring

- Compare runs on the **same machine** only. The JSON records CPU, core count
  and rustc version. `perf-compare.py` uses noise thresholds (5% for in-process,
  15% for `app.*`) and requires the ranges not to overlap. On a shared VM,
  sub-millisecond benchmarks can still swing ~10% between runs: rerun one
  that is flagged before believing it.
- `app.*` metrics are measured under Xvfb with software Vulkan (lavapipe), so
  absolute CPU numbers are inflated by rendering. Relative changes are what count.
- The benchmark corpus is pinned and checksummed (`scripts/dev/corpus.sh`).
  A change in the `corpus.*` counts means the comparison is invalid.

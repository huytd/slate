# slate: notes for agents

Native code editor in Rust on GPUI 0.3.0. Layout and features: README.md.

## Build and test (Linux)

```bash
scripts/dev/setup-linux.sh   # once per machine; idempotent
source scripts/dev/env.sh    # every shell: sets GHOSTTY_VT_LIB_DIR
cargo test
```

## How changes are made here

Every change follows the improvement loop in `docs/IMPROVING.md`:
baseline (`scripts/dev/check.sh` + `scripts/dev/perf.sh baseline`) → plan one
area → tests first → implement → verify (`check.sh`, then
`scripts/dev/perf-ab.sh <base-commit>` for an interleaved before/after table)
→ PR with the table, smoke report and screenshots/video under
`docs/proof/<round>/` → log in `docs/improvement-log.md`.
Pick work from that log's backlog.

## Gotchas

- On Linux, ⌘ bindings are Ctrl. Workspace symbol search is Ctrl+Shift+R;
  Ctrl+T opens a new tab.
- `RUST_LOG=info` shows GPUI's logs (window/GPU selection). Errors from
  `detach_and_log_err` are only visible with a logger.
- Benchmarks are `#[ignore]` tests in `src/perf.rs`; run them through `perf.sh`
  or `perf-ab.sh`, which supply the pinned corpus.
- Don't edit a script under `scripts/dev/` while it is running: bash reads
  scripts as it goes, and the run breaks.

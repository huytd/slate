# Improvement log

One entry per round of the loop in [IMPROVING.md](IMPROVING.md), newest
first, then the backlog. Numbers come from `scripts/dev/perf.sh` on the
machine named in each entry. Compare entries from the same machine only.

## Backlog

Candidates found while working. Pick from here, and add to it.

| # | Area | Item | Evidence |
|---|---|---|---|
| B1 | perf | Each keystroke recomputes whole-file state on the UI thread: outline `symbols()` rescans every line, `bracket_depths` recomputes and the editor clones the whole `Vec` every frame, `longest_line` and `dirty()` are O(file). | `doc.keystroke_frame.huge`, `doc.*.huge` in perf.rs; `editor.rs` paint, `app.rs` outline refresh |
| B2 | usability | The Welcome page chip says "⌘T Symbols", but ⌘T now opens a new tab; workspace symbols moved to ⌘⇧R. The README key table also says ⌘T / ⌘R. | `app.rs` welcome `chips`; smoke test had to use Ctrl+Shift+R |
| B3 | perf | Fuzzy symbol picker (⌘⇧R) re-scores the full symbol list on every keystroke (~40k symbols in the corpus), even when the new query extends the previous one. | `palette.fuzzy_symbols_typing` |
| B4 | perf | Idle CPU is non-zero with nothing happening (welcome page). Something repaints or polls continuously. | `app.idle_cpu` |
| B5 | dx | No logger was installed, so GPUI's `detach_and_log_err` swallowed errors silently (this hid the Linux "no window" bug). Fixed in round 0 with env_logger; consider a log file for GUI launches. | round 0 |

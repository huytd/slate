A/B `bb33289` vs `0d7a615-dirty` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.30GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 52.50 ms | 54.77 ms | +4.3% | ≈ |
| app.idle_cpu | 0.60 pct | 0.60 pct | +0.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 40.28 ms | 44.95 ms | +11.6% | ≈ |
| app.key_latency.small | 27.33 ms | 28.34 ms | +3.7% | ≈ |
| app.rss_after_open | 168 MB | 170 MB | +1.3% | ≈ |
| app.settle_cpu.big | 0.60 pct | 0.80 pct | +33.3% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 141 ms | 136 ms | -3.5% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 44.36 ms | 46.68 ms | +5.2% | ≈ |
| doc.dirty_check.huge | 1 µs | 2 µs | +15.4% | ≈ |
| doc.find_all.huge | 2.59 ms | 2.56 ms | -1.1% | ≈ |
| doc.find_all_case.huge | 2.46 ms | 2.41 ms | -2.0% | ≈ |
| doc.find_all_rare.huge | 2.20 ms | 2.25 ms | +2.2% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 794 µs | 802 µs | +1.0% | ≈ |
| doc.keystroke_frame.huge | 1.67 ms | 1.62 ms | -2.8% | ≈ |
| doc.keystroke_frame_minimap.huge | 1.64 ms | 1.65 ms | +0.4% | ≈ |
| doc.longest_line.huge | 22 µs | 23 µs | +3.6% | ≈ |
| doc.open.huge | 9.38 ms | 10.07 ms | +7.4% | ≈ |
| doc.symbols_rescan.huge | 388 µs | 375 µs | -3.4% | ≈ |
| doc.undo_redo_25_groups.big | 55 µs | 56 µs | +2.0% | ≈ |
| editor.ime_per_key.huge | 1 µs | 1 µs | +0.0% | ≈ |
| files.list | 9.34 ms | 8.43 ms | -9.8% | ≈ |
| markdown.changelog.blocks | — | 747 |  | 🆕 |
| markdown.open_view.changelog | — | 519 µs |  | 🆕 |
| markdown.parse.changelog | — | 543 µs |  | 🆕 |
| palette.fuzzy_files_typing | 431 µs | 437 µs | +1.4% | ≈ |
| palette.fuzzy_symbols_typing | 13.73 ms | 13.78 ms | +0.3% | ≈ |
| search.project_common_word | 59.82 ms | 54.51 ms | -8.9% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.12 ms | 1.06 ms | -5.7% | ≈ |
| symbols.index_workspace | 230 ms | 223 ms | -3.4% | ≈ |
| syntax.highlight_all.big | 331 ms | 332 ms | +0.4% | ≈ |
| syntax.jump_to_end_cold.big | 7.24 ms | 7.22 ms | -0.2% | ≈ |
| syntax.load_set | 1.19 ms | 1.16 ms | -2.4% | ≈ |
| syntax.repaint_after_edit.big | 5.92 ms | 6.18 ms | +4.4% | ≈ |
| syntax.settle_after_key.huge | 3.71 ms | 3.55 ms | -4.4% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 42 unchanged/info.

A/B `4009caf` vs `01fec90` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 57.52 ms | 54.58 ms | -5.1% | ≈ |
| app.idle_cpu | 0.60 pct | 0.80 pct | +33.3% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 73.63 ms | 63.42 ms | -13.9% | ≈ |
| app.key_latency.small | 33.67 ms | 33.66 ms | -0.0% | ≈ |
| app.rss_after_open | 168 MB | 168 MB | +0.0% | ≈ |
| app.settle_cpu.big | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 184 ms | 155 ms | -15.8% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 76.65 ms | 72.08 ms | -6.0% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 3.51 ms | 3.43 ms | -2.5% | ≈ |
| doc.find_all_case.huge | 3.21 ms | 3.25 ms | +1.2% | ≈ |
| doc.find_all_rare.huge | 2.89 ms | 3.22 ms | +11.6% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.15 ms | 1.12 ms | -2.9% | ≈ |
| doc.keystroke_frame.huge | 2.26 ms | 2.18 ms | -3.6% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.25 ms | 2.29 ms | +2.1% | ≈ |
| doc.longest_line.huge | 31 µs | 31 µs | +0.0% | ≈ |
| doc.open.huge | 12.83 ms | 13.01 ms | +1.4% | ≈ |
| doc.symbols_rescan.huge | 498 µs | 498 µs | -0.0% | ≈ |
| doc.undo_redo_25_groups.big | 74 µs | 71 µs | -5.0% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +5.3% | ≈ |
| files.list | 11.22 ms | 10.20 ms | -9.1% | ≈ |
| palette.fuzzy_files_typing | 628 µs | 629 µs | +0.1% | ≈ |
| palette.fuzzy_symbols_typing | 19.12 ms | 18.78 ms | -1.7% | ≈ |
| search.project_common_word | 75.85 ms | 76.17 ms | +0.4% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.03 ms | 1.04 ms | +1.7% | ≈ |
| symbols.index_workspace | 292 ms | 293 ms | +0.3% | ≈ |
| syntax.highlight_all.big | 485 ms | 505 ms | +4.1% | ≈ |
| syntax.jump_to_end_cold.big | 10.11 ms | 10.36 ms | +2.4% | ≈ |
| syntax.load_set | 1.66 ms | 1.61 ms | -3.0% | ≈ |
| syntax.repaint_after_edit.big | 8.37 ms | 8.61 ms | +2.9% | ≈ |
| syntax.settle_after_key.huge | 4.69 ms | 4.75 ms | +1.1% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 39 unchanged/info.

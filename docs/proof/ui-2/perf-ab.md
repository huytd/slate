A/B `9d73422` vs `94a72a2` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 59.63 ms | 65.67 ms | +10.1% | ≈ |
| app.idle_cpu | 0.80 pct | 0.60 pct | -25.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 58.42 ms | 53.01 ms | -9.3% | ≈ |
| app.key_latency.small | 33.18 ms | 29.88 ms | -9.9% | ≈ |
| app.rss_after_open | 166 MB | 166 MB | +0.2% | ≈ |
| app.settle_cpu.big | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 179 ms | 148 ms | -17.3% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 69.43 ms | 69.89 ms | +0.7% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 3.34 ms | 3.37 ms | +0.8% | ≈ |
| doc.find_all_case.huge | 3.12 ms | 3.14 ms | +0.7% | ≈ |
| doc.find_all_rare.huge | 2.85 ms | 2.91 ms | +2.1% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.15 ms | 1.14 ms | -0.2% | ≈ |
| doc.keystroke_frame.huge | 2.19 ms | 2.18 ms | -0.4% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.20 ms | 2.21 ms | +0.3% | ≈ |
| doc.longest_line.huge | 31 µs | 30 µs | -0.7% | ≈ |
| doc.open.huge | 13.27 ms | 12.42 ms | -6.5% | ≈ |
| doc.symbols_rescan.huge | 495 µs | 504 µs | +1.9% | ≈ |
| doc.undo_redo_25_groups.big | 74 µs | 76 µs | +2.3% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 10.53 ms | 10.94 ms | +3.9% | ≈ |
| palette.fuzzy_files_typing | 624 µs | 613 µs | -1.7% | ≈ |
| palette.fuzzy_symbols_typing | 18.58 ms | 18.25 ms | -1.8% | ≈ |
| search.project_common_word | 73.94 ms | 75.83 ms | +2.6% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.07 ms | 1.04 ms | -2.8% | ≈ |
| symbols.index_workspace | 284 ms | 279 ms | -2.0% | ≈ |
| syntax.highlight_all.big | 484 ms | 462 ms | -4.5% | ≈ |
| syntax.jump_to_end_cold.big | 10.39 ms | 9.98 ms | -4.0% | ≈ |
| syntax.load_set | 1.60 ms | 1.63 ms | +2.0% | ≈ |
| syntax.repaint_after_edit.big | 8.96 ms | 8.29 ms | -7.4% | ≈ |
| syntax.settle_after_key.huge | 4.78 ms | 5.04 ms | +5.3% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 39 unchanged/info.

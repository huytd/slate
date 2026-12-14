A/B `b0705d6` vs `bda0c16` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 106 ms | 104 ms | -1.6% | ≈ |
| app.idle_cpu | 1.00 pct | 1.20 pct | +20.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 95.95 ms | 105 ms | +9.8% | ≈ |
| app.key_latency.small | 46.41 ms | 46.79 ms | +0.8% | ≈ |
| app.rss_after_open | 167 MB | 168 MB | +0.1% | ≈ |
| app.settle_cpu.big | 1.00 pct | 1.20 pct | +20.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 232 ms | 262 ms | +12.9% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 86.26 ms | 81.89 ms | -5.1% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 5.14 ms | 4.85 ms | -5.8% | ≈ |
| doc.find_all_case.huge | 4.85 ms | 4.54 ms | -6.5% | ≈ |
| doc.find_all_rare.huge | 4.30 ms | 4.09 ms | -4.9% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.39 ms | 1.39 ms | -0.1% | ≈ |
| doc.keystroke_frame.huge | 2.58 ms | 2.55 ms | -1.3% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.78 ms | 2.64 ms | -5.1% | ≈ |
| doc.longest_line.huge | 27 µs | 28 µs | +3.3% | ≈ |
| doc.open.huge | 20.99 ms | 16.86 ms | -19.7% | ≈ |
| doc.symbols_rescan.huge | 537 µs | 523 µs | -2.6% | ≈ |
| doc.undo_redo_25_groups.big | 103 µs | 105 µs | +2.0% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 13.80 ms | 13.43 ms | -2.7% | ≈ |
| palette.fuzzy_files_typing | 705 µs | 714 µs | +1.2% | ≈ |
| palette.fuzzy_symbols_typing | 25.58 ms | 23.33 ms | -8.8% | ≈ |
| search.project_common_word | 89.73 ms | 94.97 ms | +5.8% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.15 ms | 1.14 ms | -1.2% | ≈ |
| symbols.index_workspace | 408 ms | 401 ms | -1.6% | ≈ |
| syntax.highlight_all.big | 574 ms | 584 ms | +1.7% | ≈ |
| syntax.jump_to_end_cold.big | 12.11 ms | 11.63 ms | -3.9% | ≈ |
| syntax.load_set | 2.24 ms | 2.91 ms | +29.6% | ≈ |
| syntax.repaint_after_edit.big | 9.81 ms | 9.79 ms | -0.2% | ≈ |
| syntax.settle_after_key.huge | 5.62 ms | 5.72 ms | +1.8% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 39 unchanged/info.

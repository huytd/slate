A/B `72f310d` vs `b6de28e-dirty` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 58.66 ms | 63.47 ms | +8.2% | ≈ |
| app.idle_cpu | 0.60 pct | 0.60 pct | +0.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 67.50 ms | 74.83 ms | +10.9% | ≈ |
| app.key_latency.small | 34.61 ms | 35.89 ms | +3.7% | ≈ |
| app.rss_after_open | 166 MB | 166 MB | +0.3% | ≈ |
| app.settle_cpu.big | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 152 ms | 150 ms | -1.3% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 70.99 ms | 69.66 ms | -1.9% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +5.6% | ≈ |
| doc.find_all.huge | 3.31 ms | 3.35 ms | +1.3% | ≈ |
| doc.find_all_case.huge | 3.01 ms | 3.13 ms | +3.9% | ≈ |
| doc.find_all_rare.huge | 2.86 ms | 2.84 ms | -0.6% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.12 ms | 1.13 ms | +0.5% | ≈ |
| doc.keystroke_frame.huge | 2.16 ms | 2.17 ms | +0.3% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.21 ms | 2.19 ms | -0.6% | ≈ |
| doc.longest_line.huge | 31 µs | 31 µs | +0.3% | ≈ |
| doc.open.huge | 12.85 ms | 11.22 ms | -12.7% | ≈ |
| doc.symbols_rescan.huge | 523 µs | 501 µs | -4.1% | ≈ |
| doc.undo_redo_25_groups.big | 72 µs | 72 µs | -0.1% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +5.3% | ≈ |
| files.list | 11.36 ms | 11.35 ms | -0.1% | ≈ |
| palette.fuzzy_files_typing | 644 µs | 622 µs | -3.4% | ≈ |
| palette.fuzzy_symbols_typing | 19.37 ms | 19.73 ms | +1.9% | ≈ |
| search.project_common_word | 75.56 ms | 75.25 ms | -0.4% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.06 ms | 1.05 ms | -0.4% | ≈ |
| symbols.index_workspace | 306 ms | 293 ms | -4.1% | ≈ |
| syntax.highlight_all.big | 504 ms | 493 ms | -2.1% | ≈ |
| syntax.jump_to_end_cold.big | 10.41 ms | 10.32 ms | -0.9% | ≈ |
| syntax.load_set | 1.92 ms | 1.84 ms | -3.8% | ≈ |
| syntax.repaint_after_edit.big | 8.35 ms | 8.98 ms | +7.6% | ≈ |
| syntax.settle_after_key.huge | 5.00 ms | 4.71 ms | -5.8% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 39 unchanged/info.

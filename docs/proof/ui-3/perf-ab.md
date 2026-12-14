A/B `a783419` vs `4f154f6` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 60.98 ms | 72.47 ms | +18.8% | ≈ |
| app.idle_cpu | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 74.02 ms | 67.00 ms | -9.5% | ≈ |
| app.key_latency.small | 35.18 ms | 35.04 ms | -0.4% | ≈ |
| app.rss_after_open | 167 MB | 167 MB | +0.2% | ≈ |
| app.settle_cpu.big | 0.60 pct | 0.80 pct | +33.3% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 178 ms | 159 ms | -10.7% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 73.26 ms | 68.68 ms | -6.3% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 3.35 ms | 3.40 ms | +1.6% | ≈ |
| doc.find_all_case.huge | 3.12 ms | 3.15 ms | +1.0% | ≈ |
| doc.find_all_rare.huge | 2.91 ms | 2.86 ms | -1.5% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.15 ms | 1.14 ms | -0.6% | ≈ |
| doc.keystroke_frame.huge | 2.21 ms | 2.22 ms | +0.5% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.20 ms | 2.26 ms | +2.9% | ≈ |
| doc.longest_line.huge | 31 µs | 31 µs | -1.9% | ≈ |
| doc.open.huge | 10.86 ms | 12.04 ms | +10.8% | ≈ |
| doc.symbols_rescan.huge | 506 µs | 504 µs | -0.4% | ≈ |
| doc.undo_redo_25_groups.big | 74 µs | 76 µs | +2.9% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +5.3% | ≈ |
| files.list | 11.19 ms | 10.50 ms | -6.2% | ≈ |
| palette.fuzzy_files_typing | 647 µs | 620 µs | -4.1% | ≈ |
| palette.fuzzy_symbols_typing | 18.89 ms | 18.58 ms | -1.6% | ≈ |
| search.project_common_word | 79.25 ms | 81.75 ms | +3.2% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.08 ms | 1.05 ms | -2.9% | ≈ |
| symbols.index_workspace | 320 ms | 315 ms | -1.7% | ≈ |
| syntax.highlight_all.big | 512 ms | 479 ms | -6.6% | ≈ |
| syntax.jump_to_end_cold.big | 10.27 ms | 10.44 ms | +1.6% | ≈ |
| syntax.load_set | 1.57 ms | 1.92 ms | +22.6% | ≈ |
| syntax.repaint_after_edit.big | 8.43 ms | 9.02 ms | +7.1% | ≈ |
| syntax.settle_after_key.huge | 5.00 ms | 4.86 ms | -2.8% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 39 unchanged/info.

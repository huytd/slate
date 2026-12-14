A/B `d7f1cfa` vs `2e621ae` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 57.22 ms | 63.25 ms | +10.5% | ≈ |
| app.idle_cpu | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 63.20 ms | 61.72 ms | -2.3% | ≈ |
| app.key_latency.small | 32.34 ms | 33.18 ms | +2.6% | ≈ |
| app.rss_after_open | 167 MB | 167 MB | -0.1% | ≈ |
| app.settle_cpu.big | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 183 ms | 157 ms | -14.2% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 71.71 ms | 68.52 ms | -4.4% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 3.22 ms | 3.43 ms | +6.5% | ≈ |
| doc.find_all_case.huge | 3.03 ms | 3.11 ms | +2.7% | ≈ |
| doc.find_all_rare.huge | 2.93 ms | 2.90 ms | -1.2% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.15 ms | 1.14 ms | -1.6% | ≈ |
| doc.keystroke_frame.huge | 2.18 ms | 2.19 ms | +0.3% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.21 ms | 2.27 ms | +2.6% | ≈ |
| doc.longest_line.huge | 31 µs | 31 µs | +0.7% | ≈ |
| doc.open.huge | 11.13 ms | 11.24 ms | +1.0% | ≈ |
| doc.symbols_rescan.huge | 507 µs | 522 µs | +3.1% | ≈ |
| doc.undo_redo_25_groups.big | 72 µs | 76 µs | +5.4% | ❌ slower |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 10.57 ms | 10.51 ms | -0.6% | ≈ |
| palette.fuzzy_files_typing | 626 µs | 608 µs | -2.9% | ≈ |
| palette.fuzzy_symbols_typing | 18.35 ms | 18.74 ms | +2.1% | ≈ |
| search.project_common_word | 76.77 ms | 77.92 ms | +1.5% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.07 ms | 1.04 ms | -3.3% | ≈ |
| symbols.index_workspace | 300 ms | 323 ms | +7.7% | ≈ |
| syntax.highlight_all.big | 494 ms | 471 ms | -4.6% | ≈ |
| syntax.jump_to_end_cold.big | 10.25 ms | 10.24 ms | -0.1% | ≈ |
| syntax.load_set | 1.71 ms | 1.61 ms | -5.5% | ≈ |
| syntax.repaint_after_edit.big | 8.73 ms | 8.45 ms | -3.1% | ≈ |
| syntax.settle_after_key.huge | 4.82 ms | 4.80 ms | -0.4% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 1 regressed, 38 unchanged/info.
Regressions: doc.undo_redo_25_groups.big

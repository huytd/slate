Base `baseline` vs new `after` · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.idle_cpu | 5.40 pct | 5.60 pct | +3.7% | ≈ |
| app.key_latency.huge | 1,157 ms | 115 ms | -90.1% | ✅ faster |
| app.key_latency.small | 102 ms | 62.07 ms | -39.4% | ✅ faster |
| app.rss_after_open | 166 MB | 166 MB | +0.1% | ≈ |
| app.startup_to_window | 294 ms | 233 ms | -20.7% | ✅ faster |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 92.01 ms | 78.99 ms | -14.1% | ✅ faster |
| doc.dirty_check.huge | 8.17 ms | 2 µs | -100.0% | ✅ faster |
| doc.find_all.huge | 140 ms | 122 ms | -12.8% | ✅ faster |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 32.92 ms | 1.34 ms | -95.9% | ≈ |
| doc.keystroke_frame.huge | 270 ms | 2.85 ms | -98.9% | ✅ faster |
| doc.keystroke_frame_minimap.huge | 292 ms | 2.97 ms | -99.0% | ✅ faster |
| doc.longest_line.huge | 20.09 ms | 28 µs | -99.9% | ✅ faster |
| doc.open.huge | 19.84 ms | 28.35 ms | +42.9% | ≈ |
| doc.symbols_rescan.huge | 146 ms | 509 µs | -99.7% | ✅ faster |
| doc.undo_redo_25_groups.big | 97 µs | 107 µs | +10.1% | ❌ slower |
| editor.ime_per_key.huge | 12.83 ms | 2 µs | -100.0% | ✅ faster |
| files.list | 14.58 ms | 15.51 ms | +6.4% | ≈ |
| palette.fuzzy_files_typing | 728 µs | 692 µs | -5.0% | ≈ |
| palette.fuzzy_symbols_typing | 22.69 ms | 22.41 ms | -1.2% | ≈ |
| search.project_common_word | 111 ms | 107 ms | -3.5% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.29 ms | 1.07 ms | -17.1% | ✅ faster |
| symbols.index_workspace | 476 ms | 437 ms | -8.3% | ≈ |
| syntax.highlight_all.big | 653 ms | 665 ms | +1.9% | ≈ |
| syntax.jump_to_end_cold.big | 13.72 ms | 11.86 ms | -13.6% | ✅ faster |
| syntax.load_set | 4.75 ms | 2.07 ms | -56.5% | ✅ faster |
| syntax.repaint_after_edit.big | 12.46 ms | 9.89 ms | -20.6% | ≈ |

14 improved, 1 regressed, 15 unchanged/info.
Regressions: doc.undo_redo_25_groups.big

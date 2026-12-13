Base `r2-base` vs new `r2-after` · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.idle_cpu | 5.20 pct | 4.40 pct | -15.4% | ✅ better |
| app.key_latency.huge | 107 ms | 107 ms | +0.4% | ≈ |
| app.key_latency.small | 53.39 ms | 49.87 ms | -6.6% | ≈ |
| app.rss_after_open | 167 MB | 165 MB | -0.8% | ≈ |
| app.startup_to_window | 235 ms | 253 ms | +7.7% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 90.91 ms | 81.46 ms | -10.4% | ✅ faster |
| doc.dirty_check.huge | 3 µs | 2 µs | -34.4% | ✅ faster |
| doc.find_all.huge | 130 ms | 120 ms | -7.7% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.42 ms | 1.34 ms | -5.3% | ≈ |
| doc.keystroke_frame.huge | 2.74 ms | 2.57 ms | -6.1% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.71 ms | 2.62 ms | -3.2% | ≈ |
| doc.longest_line.huge | 35 µs | 26 µs | -25.1% | ✅ faster |
| doc.open.huge | 30.18 ms | 19.65 ms | -34.9% | ✅ faster |
| doc.symbols_rescan.huge | 524 µs | 511 µs | -2.4% | ≈ |
| doc.undo_redo_25_groups.big | 103 µs | 99 µs | -3.8% | ≈ |
| editor.ime_per_key.huge | 4 µs | 2 µs | -41.7% | ✅ faster |
| files.list | 16.93 ms | 14.28 ms | -15.7% | ≈ |
| palette.fuzzy_files_typing | 853 µs | 714 µs | -16.3% | ≈ |
| palette.fuzzy_symbols_typing | 25.86 ms | 22.80 ms | -11.8% | ✅ faster |
| search.project_common_word | 105 ms | 88.97 ms | -15.4% | ✅ faster |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.17 ms | 1.06 ms | -9.3% | ✅ faster |
| symbols.index_workspace | 462 ms | 443 ms | -4.2% | ≈ |
| syntax.highlight_all.big | 582 ms | 574 ms | -1.4% | ≈ |
| syntax.jump_to_end_cold.big | 11.73 ms | 14.29 ms | +21.9% | ❌ slower |
| syntax.load_set | 2.09 ms | 4.43 ms | +112.4% | ❌ slower |
| syntax.repaint_after_edit.big | 11.45 ms | 9.65 ms | -15.7% | ✅ faster |

10 improved, 2 regressed, 18 unchanged/info.
Regressions: syntax.jump_to_end_cold.big, syntax.load_set

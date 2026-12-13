Base `r3-base` vs new `r3-after` · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.idle_cpu | 5.20 pct | 1.00 pct | -80.8% | ✅ better |
| app.idle_frames.editor | 5.00 frames | 0.00 frames | -100.0% | ✅ better |
| app.idle_renders | 5.00 renders | 0.00 renders | -100.0% | ✅ better |
| app.key_latency.huge | 117 ms | 106 ms | -9.0% | ≈ |
| app.key_latency.small | 50.15 ms | 45.94 ms | -8.4% | ≈ |
| app.rss_after_open | 165 MB | 165 MB | +0.1% | ≈ |
| app.startup_to_window | 244 ms | 235 ms | -3.7% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 80.82 ms | 81.17 ms | +0.4% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +4.8% | ≈ |
| doc.find_all.huge | 120 ms | 135 ms | +12.3% | ❌ slower |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.37 ms | 1.34 ms | -2.3% | ≈ |
| doc.keystroke_frame.huge | 2.48 ms | 2.54 ms | +2.4% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.43 ms | 2.76 ms | +13.3% | ≈ |
| doc.longest_line.huge | 29 µs | 29 µs | +2.4% | ≈ |
| doc.open.huge | 19.00 ms | 19.60 ms | +3.1% | ≈ |
| doc.symbols_rescan.huge | 497 µs | 529 µs | +6.4% | ≈ |
| doc.undo_redo_25_groups.big | 99 µs | 100 µs | +0.4% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | -4.5% | ≈ |
| files.list | 13.32 ms | 13.55 ms | +1.8% | ≈ |
| palette.fuzzy_files_typing | 712 µs | 724 µs | +1.6% | ≈ |
| palette.fuzzy_symbols_typing | 22.15 ms | 21.05 ms | -5.0% | ≈ |
| search.project_common_word | 106 ms | 95.52 ms | -10.3% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.17 ms | 1.09 ms | -6.9% | ≈ |
| symbols.index_workspace | 460 ms | 506 ms | +10.0% | ❌ slower |
| syntax.highlight_all.big | 640 ms | 604 ms | -5.6% | ≈ |
| syntax.jump_to_end_cold.big | 11.70 ms | 11.56 ms | -1.2% | ≈ |
| syntax.load_set | 2.47 ms | 4.68 ms | +89.7% | ❌ slower |
| syntax.repaint_after_edit.big | 10.25 ms | 9.83 ms | -4.2% | ≈ |

3 improved, 3 regressed, 26 unchanged/info.
Regressions: doc.find_all.huge, symbols.index_workspace, syntax.load_set

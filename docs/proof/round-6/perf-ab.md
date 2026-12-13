A/B `9fe5e31` vs `9fe5e31-dirty` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 256 ms | 97.14 ms | -62.0% | ✅ faster |
| app.idle_cpu | 1.00 pct | 1.20 pct | +20.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 97.38 ms | 103 ms | +5.9% | ≈ |
| app.key_latency.small | 53.23 ms | 49.09 ms | -7.8% | ≈ |
| app.rss_after_open | 166 MB | 166 MB | -0.1% | ≈ |
| app.settle_cpu.big | 1.00 pct | 1.00 pct | +0.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 246 ms | 232 ms | -5.7% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 78.57 ms | 88.57 ms | +12.7% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +10.0% | ≈ |
| doc.find_all.huge | 121 ms | 4.82 ms | -96.0% | ✅ faster |
| doc.find_all_case.huge | 117 ms | 4.56 ms | -96.1% | ✅ faster |
| doc.find_all_rare.huge | 115 ms | 4.03 ms | -96.5% | ✅ faster |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.37 ms | 1.38 ms | +0.6% | ≈ |
| doc.keystroke_frame.huge | 2.58 ms | 2.59 ms | +0.2% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.60 ms | 2.57 ms | -1.1% | ≈ |
| doc.longest_line.huge | 28 µs | 29 µs | +5.1% | ≈ |
| doc.open.huge | 21.21 ms | 16.75 ms | -21.0% | ≈ |
| doc.symbols_rescan.huge | 509 µs | 555 µs | +9.0% | ≈ |
| doc.undo_redo_25_groups.big | 98 µs | 98 µs | +0.7% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +4.5% | ≈ |
| files.list | 13.05 ms | 13.78 ms | +5.6% | ≈ |
| palette.fuzzy_files_typing | 697 µs | 740 µs | +6.1% | ❌ slower |
| palette.fuzzy_symbols_typing | 22.52 ms | 22.89 ms | +1.6% | ≈ |
| search.project_common_word | 93.87 ms | 95.31 ms | +1.5% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.15 ms | 1.26 ms | +9.8% | ≈ |
| symbols.index_workspace | 411 ms | 432 ms | +5.2% | ≈ |
| syntax.highlight_all.big | 554 ms | 563 ms | +1.6% | ≈ |
| syntax.jump_to_end_cold.big | 12.63 ms | 13.04 ms | +3.2% | ≈ |
| syntax.load_set | 3.02 ms | 2.12 ms | -29.8% | ≈ |
| syntax.repaint_after_edit.big | 9.99 ms | 9.76 ms | -2.2% | ≈ |
| syntax.settle_after_key.huge | 5.67 ms | 5.99 ms | +5.6% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

4 improved, 1 regressed, 34 unchanged/info.
Regressions: palette.fuzzy_files_typing

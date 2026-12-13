A/B `711cccc` vs `179db90-dirty` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.idle_cpu | 1.00 pct | 1.00 pct | +0.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 100 ms | 116 ms | +16.1% | ≈ |
| app.key_latency.small | 50.28 ms | 58.58 ms | +16.5% | ≈ |
| app.rss_after_open | 166 MB | 167 MB | +0.2% | ≈ |
| app.settle_cpu.big | 61.00 pct | 1.20 pct | -98.0% | ✅ better |
| app.settle_frames.big | 42.00 frames | 0.00 frames | -100.0% | ✅ better |
| app.startup_to_window | 252 ms | 244 ms | -3.2% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 81.04 ms | 89.30 ms | +10.2% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +4.8% | ≈ |
| doc.find_all.huge | 135 ms | 124 ms | -8.5% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.43 ms | 1.38 ms | -3.7% | ≈ |
| doc.keystroke_frame.huge | 2.78 ms | 2.62 ms | -5.6% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.75 ms | 2.79 ms | +1.8% | ≈ |
| doc.longest_line.huge | 28 µs | 28 µs | +1.4% | ≈ |
| doc.open.huge | 21.71 ms | 16.76 ms | -22.8% | ≈ |
| doc.symbols_rescan.huge | 528 µs | 551 µs | +4.3% | ≈ |
| doc.undo_redo_25_groups.big | 99 µs | 98 µs | -1.0% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 15.64 ms | 13.67 ms | -12.6% | ≈ |
| palette.fuzzy_files_typing | 690 µs | 705 µs | +2.2% | ≈ |
| palette.fuzzy_symbols_typing | 27.86 ms | 26.46 ms | -5.0% | ≈ |
| search.project_common_word | 104 ms | 103 ms | -1.4% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.22 ms | 1.23 ms | +0.9% | ≈ |
| symbols.index_workspace | 467 ms | 437 ms | -6.5% | ≈ |
| syntax.highlight_all.big | 584 ms | 588 ms | +0.6% | ≈ |
| syntax.jump_to_end_cold.big | 11.72 ms | 12.81 ms | +9.3% | ≈ |
| syntax.load_set | 2.21 ms | 2.33 ms | +5.4% | ≈ |
| syntax.repaint_after_edit.big | 11.42 ms | 9.78 ms | -14.4% | ≈ |
| syntax.settle_after_key.huge | 3,722 ms | 6.13 ms | -99.8% | ✅ faster |
| syntax.settle_lines_after_key.huge | 62,187 lines | 64.00 lines | -99.9% | ✅ better |

4 improved, 0 regressed, 32 unchanged/info.

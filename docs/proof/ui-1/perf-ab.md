A/B `bea3e93` vs `573b30b` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 58.77 ms | 61.12 ms | +4.0% | ≈ |
| app.idle_cpu | 0.60 pct | 0.60 pct | +0.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 58.59 ms | 65.18 ms | +11.2% | ≈ |
| app.key_latency.small | 31.72 ms | 33.48 ms | +5.5% | ≈ |
| app.rss_after_open | 167 MB | 167 MB | -0.1% | ≈ |
| app.settle_cpu.big | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 147 ms | 152 ms | +3.4% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 74.43 ms | 71.76 ms | -3.6% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 3.40 ms | 3.24 ms | -4.5% | ≈ |
| doc.find_all_case.huge | 3.09 ms | 2.99 ms | -3.2% | ≈ |
| doc.find_all_rare.huge | 2.93 ms | 2.88 ms | -1.8% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.12 ms | 1.14 ms | +1.6% | ≈ |
| doc.keystroke_frame.huge | 2.13 ms | 2.22 ms | +3.9% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.15 ms | 2.18 ms | +1.4% | ≈ |
| doc.longest_line.huge | 31 µs | 31 µs | -0.6% | ≈ |
| doc.open.huge | 13.05 ms | 12.63 ms | -3.2% | ≈ |
| doc.symbols_rescan.huge | 496 µs | 517 µs | +4.2% | ≈ |
| doc.undo_redo_25_groups.big | 71 µs | 73 µs | +2.0% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 10.41 ms | 11.74 ms | +12.8% | ≈ |
| palette.fuzzy_files_typing | 634 µs | 623 µs | -1.8% | ≈ |
| palette.fuzzy_symbols_typing | 19.24 ms | 18.32 ms | -4.7% | ≈ |
| search.project_common_word | 73.17 ms | 75.83 ms | +3.6% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.04 ms | 1.06 ms | +1.5% | ≈ |
| symbols.index_workspace | 278 ms | 296 ms | +6.4% | ≈ |
| syntax.highlight_all.big | 473 ms | 490 ms | +3.6% | ≈ |
| syntax.jump_to_end_cold.big | 10.05 ms | 10.45 ms | +4.0% | ≈ |
| syntax.load_set | 1.67 ms | 1.69 ms | +1.4% | ≈ |
| syntax.repaint_after_edit.big | 8.68 ms | 8.74 ms | +0.7% | ≈ |
| syntax.settle_after_key.huge | 4.75 ms | 5.05 ms | +6.1% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 39 unchanged/info.

A/B `4376360` vs `4376360-dirty` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.idle_cpu | 1.20 pct | 1.00 pct | -16.7% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 96.36 ms | 101 ms | +5.0% | ≈ |
| app.key_latency.small | 48.07 ms | 50.53 ms | +5.1% | ≈ |
| app.rss_after_open | 166 MB | 166 MB | +0.1% | ≈ |
| app.startup_to_window | 242 ms | 198 ms | -18.2% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 87.09 ms | 85.44 ms | -1.9% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 123 ms | 132 ms | +7.4% | ❌ slower |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.36 ms | 1.36 ms | -0.4% | ≈ |
| doc.keystroke_frame.huge | 2.60 ms | 2.61 ms | +0.5% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.54 ms | 2.64 ms | +3.9% | ≈ |
| doc.longest_line.huge | 28 µs | 34 µs | +19.8% | ≈ |
| doc.open.huge | 17.54 ms | 16.60 ms | -5.4% | ≈ |
| doc.symbols_rescan.huge | 508 µs | 523 µs | +3.0% | ≈ |
| doc.undo_redo_25_groups.big | 100 µs | 100 µs | +0.2% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 14.62 ms | 13.98 ms | -4.4% | ≈ |
| palette.fuzzy_files_typing | 748 µs | 718 µs | -4.1% | ≈ |
| palette.fuzzy_symbols_typing | 25.74 ms | 21.31 ms | -17.2% | ≈ |
| search.project_common_word | 101 ms | 93.12 ms | -7.4% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.29 ms | 1.16 ms | -10.0% | ≈ |
| symbols.index_workspace | 443 ms | 439 ms | -0.9% | ≈ |
| syntax.highlight_all.big | 594 ms | 565 ms | -5.0% | ≈ |
| syntax.jump_to_end_cold.big | 12.13 ms | 12.06 ms | -0.6% | ≈ |
| syntax.load_set | 3.53 ms | 3.11 ms | -12.0% | ≈ |
| syntax.repaint_after_edit.big | 9.84 ms | 9.84 ms | -0.1% | ≈ |

0 improved, 1 regressed, 31 unchanged/info.
Regressions: doc.find_all.huge

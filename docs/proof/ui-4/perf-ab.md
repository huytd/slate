A/B `316b1fc` vs `96e46d7` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.find_latency.huge | 62.44 ms | 61.02 ms | -2.3% | ≈ |
| app.idle_cpu | 0.60 pct | 0.60 pct | +0.0% | ≈ |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 62.01 ms | 59.77 ms | -3.6% | ≈ |
| app.key_latency.small | 32.47 ms | 34.34 ms | +5.8% | ≈ |
| app.rss_after_open | 166 MB | 166 MB | +0.1% | ≈ |
| app.settle_cpu.big | 0.80 pct | 0.80 pct | +0.0% | ≈ |
| app.settle_frames.big | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.startup_to_window | 151 ms | 148 ms | -2.0% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 72.67 ms | 72.19 ms | -0.7% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +5.6% | ≈ |
| doc.find_all.huge | 3.50 ms | 3.27 ms | -6.6% | ≈ |
| doc.find_all_case.huge | 3.10 ms | 2.98 ms | -4.0% | ≈ |
| doc.find_all_rare.huge | 2.88 ms | 2.88 ms | -0.1% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.15 ms | 1.14 ms | -0.8% | ≈ |
| doc.keystroke_frame.huge | 2.23 ms | 2.19 ms | -1.6% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.19 ms | 2.25 ms | +2.6% | ≈ |
| doc.longest_line.huge | 31 µs | 31 µs | -1.3% | ≈ |
| doc.open.huge | 11.60 ms | 14.36 ms | +23.9% | ≈ |
| doc.symbols_rescan.huge | 501 µs | 500 µs | -0.1% | ≈ |
| doc.undo_redo_25_groups.big | 75 µs | 72 µs | -4.2% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 10.52 ms | 10.58 ms | +0.6% | ≈ |
| palette.fuzzy_files_typing | 618 µs | 618 µs | +0.0% | ≈ |
| palette.fuzzy_symbols_typing | 18.67 ms | 18.37 ms | -1.6% | ≈ |
| search.project_common_word | 73.99 ms | 75.40 ms | +1.9% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.05 ms | 1.11 ms | +6.4% | ≈ |
| symbols.index_workspace | 299 ms | 299 ms | +0.3% | ≈ |
| syntax.highlight_all.big | 489 ms | 496 ms | +1.5% | ≈ |
| syntax.jump_to_end_cold.big | 10.30 ms | 10.47 ms | +1.7% | ≈ |
| syntax.load_set | 1.59 ms | 1.64 ms | +2.7% | ≈ |
| syntax.repaint_after_edit.big | 8.59 ms | 8.41 ms | -2.1% | ≈ |
| syntax.settle_after_key.huge | 4.64 ms | 4.84 ms | +4.3% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 39 unchanged/info.

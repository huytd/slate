A/B `4376360` vs `4376360-dirty` · 3 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.80GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| app.idle_cpu | 1.00 pct | 1.20 pct | +20.0% | ❌ worse |
| app.idle_frames.editor | 0.00 frames | 0.00 frames | +0.0% | ≈ |
| app.idle_renders | 0.00 renders | 0.00 renders | +0.0% | ≈ |
| app.key_latency.huge | 102 ms | 106 ms | +4.1% | ≈ |
| app.key_latency.small | 48.29 ms | 56.04 ms | +16.0% | ❌ slower |
| app.rss_after_open | 166 MB | 166 MB | +0.2% | ≈ |
| app.startup_to_window | 203 ms | 248 ms | +22.2% | ≈ |
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 93.06 ms | 93.68 ms | +0.7% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +4.8% | ≈ |
| doc.find_all.huge | 129 ms | 124 ms | -3.8% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.41 ms | 1.35 ms | -4.5% | ≈ |
| doc.keystroke_frame.huge | 2.75 ms | 2.64 ms | -4.0% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.68 ms | 2.61 ms | -2.7% | ≈ |
| doc.longest_line.huge | 28 µs | 29 µs | +1.1% | ≈ |
| doc.open.huge | 21.52 ms | 16.54 ms | -23.1% | ≈ |
| doc.symbols_rescan.huge | 541 µs | 581 µs | +7.3% | ≈ |
| doc.undo_redo_25_groups.big | 100 µs | 99 µs | -0.5% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 15.56 ms | 14.25 ms | -8.4% | ≈ |
| palette.fuzzy_files_typing | 728 µs | 721 µs | -1.0% | ≈ |
| palette.fuzzy_symbols_typing | 21.86 ms | 22.57 ms | +3.3% | ≈ |
| search.project_common_word | 97.78 ms | 114 ms | +16.6% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.18 ms | 1.25 ms | +5.8% | ≈ |
| symbols.index_workspace | 462 ms | 470 ms | +1.6% | ≈ |
| syntax.highlight_all.big | 609 ms | 606 ms | -0.6% | ≈ |
| syntax.jump_to_end_cold.big | 11.56 ms | 11.66 ms | +0.9% | ≈ |
| syntax.load_set | 5.18 ms | 2.76 ms | -46.6% | ✅ faster |
| syntax.repaint_after_edit.big | 9.87 ms | 9.74 ms | -1.3% | ≈ |

1 improved, 2 regressed, 29 unchanged/info.
Regressions: app.idle_cpu, app.key_latency.small

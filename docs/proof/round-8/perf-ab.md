A/B `d7f1cfa` vs `8d5ce00` · 5 interleaved runs a side · Intel(R) Xeon(R) Processor @ 2.10GHz × 4 · medians of run medians

| Metric | Base | New | Δ | |
|---|---:|---:|---:|---|
| corpus.files | 1,860 | 1,860 | +0.0% |  |
| corpus.symbols | 40,126 | 40,126 | +0.0% |  |
| doc.bracket_depths.huge | 71.10 ms | 70.72 ms | -0.5% | ≈ |
| doc.dirty_check.huge | 2 µs | 2 µs | +0.0% | ≈ |
| doc.find_all.huge | 3.22 ms | 3.25 ms | +0.9% | ≈ |
| doc.find_all_case.huge | 3.06 ms | 2.99 ms | -2.4% | ≈ |
| doc.find_all_rare.huge | 2.84 ms | 2.87 ms | +0.9% | ≈ |
| doc.huge.lines | 124,331 | 124,331 | +0.0% |  |
| doc.keystroke_frame.big | 1.14 ms | 1.15 ms | +0.8% | ≈ |
| doc.keystroke_frame.huge | 2.16 ms | 2.26 ms | +4.4% | ≈ |
| doc.keystroke_frame_minimap.huge | 2.16 ms | 2.21 ms | +2.1% | ≈ |
| doc.longest_line.huge | 31 µs | 31 µs | -1.0% | ≈ |
| doc.open.huge | 10.85 ms | 10.83 ms | -0.1% | ≈ |
| doc.symbols_rescan.huge | 492 µs | 494 µs | +0.5% | ≈ |
| doc.undo_redo_25_groups.big | 75 µs | 71 µs | -4.7% | ≈ |
| editor.ime_per_key.huge | 2 µs | 2 µs | +0.0% | ≈ |
| files.list | 10.29 ms | 10.15 ms | -1.4% | ≈ |
| palette.fuzzy_files_typing | 618 µs | 635 µs | +2.9% | ≈ |
| palette.fuzzy_symbols_typing | 18.66 ms | 19.29 ms | +3.4% | ≈ |
| search.project_common_word | 73.50 ms | 72.45 ms | -1.4% | ≈ |
| search.window.hits | 25,072 | 25,072 | +0.0% |  |
| symbols.definitions_x8 | 1.07 ms | 1.04 ms | -3.3% | ≈ |
| symbols.index_workspace | 274 ms | 282 ms | +3.1% | ≈ |
| syntax.highlight_all.big | 481 ms | 480 ms | -0.2% | ≈ |
| syntax.jump_to_end_cold.big | 10.30 ms | 10.03 ms | -2.7% | ≈ |
| syntax.load_set | 1.64 ms | 1.68 ms | +2.3% | ≈ |
| syntax.repaint_after_edit.big | 8.34 ms | 9.10 ms | +9.2% | ≈ |
| syntax.settle_after_key.huge | 5.03 ms | 4.96 ms | -1.4% | ≈ |
| syntax.settle_lines_after_key.huge | 64.00 lines | 64.00 lines | +0.0% | ≈ |

0 improved, 0 regressed, 29 unchanged/info.

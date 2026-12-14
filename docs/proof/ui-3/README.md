# UI round 3: find-in-files results read like code

Backlog item U-b, from round 1's audit. Each result line had its indentation
stripped and was drawn in one colour. Each match and its context therefore lost
the shape of the code around it. Also, results came in a different file order
each time.

Search `resolve_redirects`:

| Before | After |
|---|---|
| ![before](before-redirects.png) | ![after](after-redirects.png) |

Search `except`:

| Before | After |
|---|---|
| ![before](before-except.png) | ![after](after-except.png) |

Before:
- `try:`, the import inside it and `except ImportError:` all sit at the same
  indent.
- Every line is the same grey.

After:
- Each block keeps its indentation and the file's syntax colours.
- Matches keep their highlight.
- Context lines are dimmed, so matched lines stand out.
- Files come in path order. In the two "before" shots of the same search, the
  first file differs (`sessions.py` here; `models.py` in another run).

## Change

- **Indentation.** Each block (a match and its ±2 context lines) keeps its
  indentation, minus what all its non-blank lines share (`block_dedent`). Tabs
  show as four spaces.
- **Colours.** Each block is highlighted with the file's syntax as a unit, so a
  docstring or bracket opened in it carries on. Blocks are highlighted only when
  they first scroll into view, then cached until the results change.
  `hit_runs` merges the syntax runs (bytes) with the match spans (chars) into
  the drawn pieces.
- **Order.** Results are sorted by path. ripgrep searches files in parallel and
  sends them in whatever order they finish.

## Tests

- Unit:
  - `result_blocks_keep_their_shape_without_the_files_indent`
  - `result_lines_are_split_into_syntax_and_match_runs` (multi-byte text, tabs,
    no tokens)
  - `search_results_come_in_path_order`
- Smoke, new step "find in files: results in path order": search
  `resolve_redirects` and click the third row. It must open `models.py` at its
  match on line 772. The step is deterministic now; before, it depended on
  ripgrep's order.
- `check.sh`: all checks passed, 0 warnings, 64 tests ×3, smoke 18/18
  ([`smoke-report.md`](smoke-report.md)).

## Speed

[`perf-ab.md`](perf-ab.md), against round 2: 0 improved, 0 regressed, 39 unchanged. Project search (`search.project_common_word`, which now also sorts its results) went 79.3 → 81.8 ms, within noise. Drawing results is not in the benchmarks; blocks are highlighted only as they scroll into view, once.

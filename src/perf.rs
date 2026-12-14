//! Performance benchmarks for the editor's hot paths.
//!
//! These are `#[ignore]`d tests so `cargo test` stays fast; run them with
//! `scripts/dev/perf.sh`, which builds a pinned corpus and passes it in via
//! `SLATE_PERF_CORPUS`. Each benchmark prints one machine-readable line:
//!
//!   PERF {"name":"doc.keystroke_frame.huge","median":1.23,"min":1.10,"unit":"ms","iters":50}
//!
//! `scripts/dev/perf-compare.py` diffs two result files. Medians are used for
//! comparisons; `min` is reported as a noise check.
//!
//! Keep the names stable: they key the history in docs/improvement-log.md.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::doc::{Doc, find_all};
use crate::symbols::{self, SearchOpts, line_comment};
use crate::syntax::{BUILTIN_THEME, HlCache, Syntax};

/// Visible lines in a typical editor viewport.
const VIEWPORT: usize = 60;
const MINIMAP: usize = 460;

fn corpus() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("SLATE_PERF_CORPUS")?);
    p.is_dir().then_some(p)
}

/// The biggest single Rust file in the corpus (gpui's window.rs, ~12k lines).
fn big_file(root: &Path) -> PathBuf {
    root.join("gpui-0.3.0/src/window.rs")
}

/// A ~125k-line file: the big file repeated 10x, generated once next to (not
/// inside) the corpus so it doesn't change what the workspace benchmarks see.
fn huge_file(root: &Path) -> PathBuf {
    let p = root.with_file_name("perf-generated").join("huge.rs");
    if !p.exists() {
        let text = std::fs::read_to_string(big_file(root)).unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text.repeat(10)).unwrap();
    }
    p
}

fn report(name: &str, unit: &str, mut samples: Vec<f64>) {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = samples[samples.len() / 2];
    let min = samples[0];
    println!(
        "PERF {{\"name\":\"{name}\",\"median\":{median:.4},\"min\":{min:.4},\"unit\":\"{unit}\",\"iters\":{}}}",
        samples.len()
    );
}

/// Informational counters (corpus size, result counts): not timed, but a change
/// means the comparison isn't apples to apples or behaviour changed.
fn info(name: &str, value: usize) {
    println!("PERF {{\"name\":\"{name}\",\"median\":{value},\"min\":{value},\"unit\":\"count\",\"iters\":1}}");
}

/// Time `f` `iters` times after one warm-up run; milliseconds.
fn bench<T>(name: &str, iters: usize, mut f: impl FnMut() -> T) {
    black_box(f());
    let samples = (0..iters)
        .map(|_| {
            let t = Instant::now();
            black_box(f());
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    report(name, "ms", samples);
}

macro_rules! need_corpus {
    () => {
        match corpus() {
            Some(c) => c,
            None => {
                eprintln!("SLATE_PERF_CORPUS not set; skipping (run scripts/dev/perf.sh)");
                return;
            }
        }
    };
}

fn ready_syntax() -> std::sync::Arc<Syntax> {
    let syn = Syntax::new(BUILTIN_THEME);
    syn.set();
    syn
}

// ---------------------------------------------------------------------------
// workspace: file listing, symbol index, fuzzy pickers, project search

#[test]
#[ignore]
fn perf_workspace() {
    let root = need_corpus!();
    let files = symbols::list_files(&root).unwrap();
    info("corpus.files", files.len());
    bench("files.list", 10, || symbols::list_files(&root).unwrap().len());

    let idx = symbols::index_workspace(&root).unwrap();
    info("corpus.symbols", idx.len());
    bench("symbols.index_workspace", 5, || symbols::index_workspace(&root).unwrap().len());

    let names: Vec<String> = ["Window", "new", "render", "Context", "get", "Error", "parse", "handle_input"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    bench("symbols.definitions_x8", 20, || names.iter().map(|n| idx.definitions(n, Some("gpui-0.3.0/src/app.rs")).len()).sum::<usize>());

    // ⌘P: fuzzy over every path, as the user types a query one char at a time.
    let file_refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let typed = ["w", "wi", "win", "wind", "windo", "window", "window.", "window.r"];
    bench("palette.fuzzy_files_typing", 20, || {
        typed.iter().map(|q| crate::palette::fuzzy(q, file_refs.iter().copied(), true, 200).len()).sum::<usize>()
    });

    // ⌘T: fuzzy over every symbol name in the workspace.
    let sym_names: Vec<&str> = idx.iter().map(|s| &*s.name).collect();
    let typed = ["r", "re", "ren", "rend", "rende", "render"];
    bench("palette.fuzzy_symbols_typing", 10, || {
        typed.iter().map(|q| crate::palette::fuzzy(q, sym_names.iter().copied(), false, 200).len()).sum::<usize>()
    });

    // ⌘⇧F: ripgrep + JSON parsing + context blocks.
    let o = SearchOpts { regex: false, case: false, word: false };
    let (hits, _) = symbols::search(&root, "window", &o, 20_000).unwrap();
    info("search.window.hits", hits.len());
    bench("search.project_common_word", 10, || symbols::search(&root, "window", &o, 20_000).unwrap().0.len());
}

// ---------------------------------------------------------------------------
// syntax highlighting

#[test]
#[ignore]
fn perf_syntax() {
    let root = need_corpus!();
    bench("syntax.load_set", 3, || two_face::syntax::extra_newlines().syntaxes().len());

    let syn = ready_syntax();
    let path = big_file(&root);
    let doc = Doc::open(&path, "window.rs".into());
    let n = doc.rope.len_lines();

    // Opening a file and scrolling to the end (⌘↓ / go to line).
    bench("syntax.jump_to_end_cold.big", 5, || {
        let mut hl = HlCache::new();
        hl.get(&syn, &path, &doc.rope, n - VIEWPORT, n).len()
    });
    // Whole-file highlight (the background `work` pass, unbudgeted).
    bench("syntax.highlight_all.big", 3, || {
        let mut hl = HlCache::new();
        hl.get(&syn, &path, &doc.rope, 0, n).len()
    });
    // Edit near the top, then repaint a viewport in the middle.
    let mut hl = HlCache::new();
    hl.get(&syn, &path, &doc.rope, 0, n);
    bench("syntax.repaint_after_edit.big", 10, || {
        hl.edited(10, 10, 10);
        hl.get(&syn, &path, &doc.rope, n / 2, n / 2 + VIEWPORT).len()
    });

    // One key typed mid-way through a huge file whose highlighting is complete:
    // the background `work` (4 ms slices, one per frame) until every line is
    // exact again. Lines parsed is the deterministic twin of the time.
    let huge = huge_file(&root);
    let mut doc = Doc::open(&huge, "huge.rs".into());
    let n = doc.rope.len_lines();
    while doc.hl.work(&syn, &huge, &doc.rope, Duration::from_secs(60)) {}
    doc.goto(n / 2, 0);
    let mut parsed = vec![];
    bench("syntax.settle_after_key.huge", 3, || {
        doc.type_char('x');
        let top = n / 2 - VIEWPORT / 2;
        doc.hl.get(&syn, &huge, &doc.rope, top, top + VIEWPORT);
        let before = doc.hl.highlighted;
        while doc.hl.work(&syn, &huge, &doc.rope, Duration::from_millis(4)) {}
        parsed.push((doc.hl.highlighted - before) as f64);
    });
    report("syntax.settle_lines_after_key.huge", "lines", parsed);
}

// ---------------------------------------------------------------------------
// document model

/// What one keystroke costs the UI thread: the edit itself plus everything the
/// editor and app recompute for the next frame (see editor.rs `paint` and
/// app.rs's per-frame outline refresh).
fn keystroke_frame(doc: &mut Doc, syn: &Syntax, c: char, minimap: bool) {
    doc.type_char(c);
    let top = doc.rope.char_to_line(doc.cursor).saturating_sub(VIEWPORT / 2);
    let path = doc.path.clone();
    let rope = doc.rope.clone();
    black_box(doc.hl.get(syn, &path, &rope, top, top + VIEWPORT));
    if minimap {
        // editor.rs `minimap_paint`: 2px rows, so a 920px window shows ~460 lines.
        let mm = top.saturating_sub(MINIMAP / 2);
        black_box(doc.hl.get_display(syn, &path, &rope, mm, mm + MINIMAP));
    }
    let comment = line_comment(&path);
    black_box(doc.bracket_depths(comment, top, top + VIEWPORT));
    black_box(doc.longest_line());
    black_box(doc.dirty());
    black_box(doc.symbols());
}

fn keystroke_bench(name: &str, path: &Path, syn: &Syntax, keys: usize, minimap: bool) {
    let mut doc = Doc::open(path, path.file_name().unwrap().to_string_lossy().into_owned());
    let mid = doc.rope.len_lines() / 2;
    doc.goto(mid, 0);
    // Prime the caches the way an open, already-painted editor would have them.
    keystroke_frame(&mut doc, syn, ' ', minimap);
    let samples = "fn typed_by_bench() { let x = 1; }\n"
        .chars()
        .cycle()
        .take(keys)
        .map(|c| {
            let t = Instant::now();
            keystroke_frame(&mut doc, syn, c, minimap);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    report(name, "ms", samples);
}

#[test]
#[ignore]
fn perf_doc() {
    let root = need_corpus!();
    let syn = ready_syntax();
    let big = big_file(&root);
    let huge = huge_file(&root);
    info("doc.huge.lines", Doc::open(&huge, "huge.rs".into()).rope.len_lines());

    bench("doc.open.huge", 5, || Doc::open(&huge, "huge.rs".into()).rope.len_chars());

    keystroke_bench("doc.keystroke_frame.big", &big, &syn, 200, false);
    keystroke_bench("doc.keystroke_frame.huge", &huge, &syn, 100, false);
    keystroke_bench("doc.keystroke_frame_minimap.huge", &huge, &syn, 100, true);

    let mut doc = Doc::open(&huge, "huge.rs".into());
    bench("doc.find_all.huge", 5, || find_all(&doc.rope, "self", false, 100_000).len());
    bench("doc.find_all_case.huge", 5, || find_all(&doc.rope, "self", true, 100_000).len());
    // The find bar's per-frame search (limit 20k) for a word that is not
    // there: the whole file is scanned. Runs again on every edit while the bar is open.
    bench("doc.find_all_rare.huge", 5, || find_all(&doc.rope, "zq_not_here", false, 20_000).len());
    bench("doc.symbols_rescan.huge", 3, || {
        doc.type_char('x');
        doc.symbols().len()
    });
    bench("doc.bracket_depths.huge", 3, || {
        doc.type_char('x');
        let n = doc.rope.len_lines();
        doc.bracket_depths("//", n - VIEWPORT, n).len()
    });
    bench("doc.longest_line.huge", 5, || {
        doc.type_char('x');
        doc.longest_line()
    });
    bench("doc.dirty_check.huge", 5, || {
        doc.type_char('x');
        doc.dirty()
    });
    // The platform text-input calls one typed key makes (editor.rs
    // `EntityInputHandler`): report the caret, then insert at it.
    bench("editor.ime_per_key.huge", 10, || {
        doc.type_char('x');
        let u = crate::editor::char_to_utf16(&doc.rope, doc.cursor);
        crate::editor::utf16_to_char(&doc.rope, u)
    });

    // Scrollbar change markers for a file the branch added (every line
    // marked): per painted frame with the markers unchanged, and when they
    // were just replaced (after a save re-diffs the file).
    {
        use crate::editor::{Marker, ScrollbarMarks};
        let n = doc.rope.len_lines();
        let marks = std::sync::Arc::new((0..n).map(|l| (l, Marker::Added)).collect::<std::collections::HashMap<_, _>>());
        let mut sb = ScrollbarMarks::default();
        bench("editor.scrollbar_marks_frame.huge", 20, || sb.runs(&marks, n, 900.0).len());
        // Two equal maps behind different Arcs, alternated: always "new" markers.
        let alt = [marks.clone(), std::sync::Arc::new((*marks).clone())];
        let mut i = 0;
        bench("editor.scrollbar_marks_rebuild.huge", 10, || {
            i ^= 1;
            sb.runs(&alt[i], n, 900.0).len()
        });
    }

    // Undo/redo a burst of typing.
    let mut doc = Doc::open(&big, "window.rs".into());
    doc.goto(100, 0);
    for (i, c) in "let y = 2;\n".chars().cycle().take(500).enumerate() {
        doc.type_char(c);
        if i % 20 == 0 {
            doc.seal();
        }
    }
    doc.seal();
    bench("doc.undo_redo_25_groups.big", 10, || {
        for _ in 0..25 {
            doc.undo();
        }
        for _ in 0..25 {
            doc.redo();
        }
        doc.version
    });
}

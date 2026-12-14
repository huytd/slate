//! Sidebar views: file tree, outline (symbols of the active file), project search.
//! 22 px rows, twisties, Lucide file icons, git decorations.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use gpui::{
    AnyElement, App as GpuiApp, Context, Div, Entity, Hsla, IntoElement, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use crate::app::AppView;
use crate::doc::Doc;
use crate::icons::{self, file_icon, symbol_icon};
use crate::input::TextInput;
use crate::symbols::{self, Hit, Kind, SearchOpts, Symbol};
use crate::theme::Theme;

#[derive(Clone)]
pub enum PanelAction {
    Open { path: PathBuf, line: Option<usize>, col: usize },
}

pub const ROW_H: f32 = 22.0;
/// Slightly roomier than sidebar rows: search results live in the editor pane.
const SEARCH_ROW_H: f32 = 28.0;
const INDENT: f32 = 12.0;

fn row_el(th: &Theme, selected: bool, id: impl Into<gpui::ElementId>) -> gpui::Stateful<Div> {
    let mut d = div()
        .id(id)
        .h(px(ROW_H))
        .w_full()
        .flex()
        .items_center()
        .flex_none()
        .rounded(px(4.));
    if selected {
        d = d.bg(th.list_sel);
    } else {
        let hover = th.hover;
        d = d.hover(move |this| this.bg(hover));
    }
    d
}

fn twistie_el(open: bool, th: &Theme) -> AnyElement {
    let g = if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
    div().w(px(16.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(g, 14.0, th.text_ui)).into_any_element()
}

pub fn open_action(app: &Entity<AppView>, path: PathBuf, line: Option<usize>, col: usize) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut GpuiApp) + 'static {
    let app = app.clone();
    move |_: &gpui::ClickEvent, _window, cx| {
        let _ = app.update(cx, |a, cx| a.handle_panel_action(PanelAction::Open { path: path.clone(), line, col }, cx));
    }
}

// ── file tree ─────────────────────────────────────────────────────────────────

struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<String>,
}

impl Default for Dir {
    fn default() -> Self {
        Dir { dirs: BTreeMap::new(), files: vec![] }
    }
}

type TreeRow = (usize, String, String, bool); // depth, name, rel, is_dir

pub struct FileTree {
    root_dir: PathBuf,
    files: Arc<Vec<String>>,
    tree: Dir,
    expanded: HashSet<String>,
    rows: Vec<TreeRow>,
    rows_key: (usize, u64),
    generation: u64,
    reveal: Option<String>,
    pub scroll: UniformListScrollHandle,
}

impl FileTree {
    pub fn new(root: &Path) -> Self {
        FileTree {
            root_dir: root.to_path_buf(),
            files: Arc::new(vec![]),
            tree: Dir::default(),
            expanded: HashSet::new(),
            rows: vec![],
            rows_key: (usize::MAX, 0),
            generation: 0,
            reveal: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn set_files(&mut self, files: Arc<Vec<String>>) {
        let mut root = Dir::default();
        for f in files.iter() {
            let parts: Vec<&str> = f.split('/').collect();
            let mut d = &mut root;
            for p in &parts[..parts.len() - 1] {
                d = d.dirs.entry(p.to_string()).or_default();
            }
            d.files.push(f.clone());
        }
        self.tree = root;
        self.files = files;
        self.generation += 1;
    }

    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.generation += 1;
    }

    /// Expand the folders above `rel` and scroll it into view.
    pub fn reveal(&mut self, rel: &str) {
        let mut acc = String::new();
        let parts: Vec<&str> = rel.split('/').collect();
        for p in &parts[..parts.len().saturating_sub(1)] {
            acc.push_str(p);
            acc.push('/');
            self.expanded.insert(acc.clone());
        }
        self.generation += 1;
        self.reveal = Some(rel.to_string());
    }

    fn rebuild(&mut self) {
        fn walk(d: &Dir, depth: usize, prefix: &str, exp: &HashSet<String>, out: &mut Vec<TreeRow>) {
            let mut names: Vec<&String> = d.dirs.keys().collect();
            names.sort_by_key(|n| n.to_lowercase());
            for name in names {
                let mut child = &d.dirs[name];
                let mut label = name.clone();
                let mut key = format!("{prefix}{name}/");
                // compact single-child folder chains: src/core
                while child.files.is_empty() && child.dirs.len() == 1 {
                    let (n2, c2) = child.dirs.iter().next().unwrap();
                    label = format!("{label}/{n2}");
                    key = format!("{key}{n2}/");
                    child = c2;
                }
                out.push((depth, label, key.clone(), true));
                if exp.contains(&key) {
                    walk(child, depth + 1, &key, exp, out);
                }
            }
            let mut files: Vec<&String> = d.files.iter().collect();
            files.sort_by_key(|f| f.rsplit('/').next().unwrap_or(f).to_lowercase());
            for f in files {
                out.push((depth, f.rsplit('/').next().unwrap_or(f).to_string(), f.clone(), false));
            }
        }
        self.rows.clear();
        let mut exp = self.expanded.clone();
        for k in self.expanded.iter() {
            let mut acc = String::new();
            for seg in k.trim_end_matches('/').split('/') {
                acc.push_str(seg);
                acc.push('/');
                exp.insert(acc.clone());
            }
        }
        walk(&self.tree, 0, "", &exp, &mut self.rows);
    }

    pub fn toggle(&mut self, key: String) {
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        self.generation += 1;
    }

    /// `menu_open`: no row tooltips then, they would cover the menu.
    pub fn element(&mut self, th: &Theme, active: Option<&Path>, status: &HashMap<PathBuf, char>, menu_open: bool, app: &Entity<AppView>) -> AnyElement {
        let active_rel = active.and_then(|p| p.strip_prefix(&self.root_dir).ok()).map(|p| p.to_string_lossy().to_string());
        if self.rows_key != (self.expanded.len(), self.generation) {
            self.rebuild();
            self.rows_key = (self.expanded.len(), self.generation);
        }
        if let Some(rel) = self.reveal.take() {
            if let Some(r) = self.rows.iter().position(|row| row.2 == rel) {
                self.scroll.scroll_to_item(r, ScrollStrategy::Nearest);
            }
        }
        // folders containing changed files are tinted
        let mut changed_dirs: HashMap<String, char> = HashMap::new();
        for (p, s) in status {
            if let Ok(rel) = p.strip_prefix(&self.root_dir) {
                let rel = rel.to_string_lossy();
                let mut acc = String::new();
                let parts: Vec<&str> = rel.split('/').collect();
                for seg in &parts[..parts.len().saturating_sub(1)] {
                    acc.push_str(seg);
                    acc.push('/');
                    changed_dirs.entry(acc.clone()).or_insert(*s);
                }
            }
        }
        let rows = self.rows.clone();
        let root_dir = self.root_dir.clone();
        let expanded = self.expanded.clone();
        let th = th.clone();
        let active_rel = active_rel.clone();
        let status = status.clone();
        let changed_dirs = changed_dirs.clone();
        let app_t = app.clone();
        let scroll = self.scroll.clone();
        let list = uniform_list("file-tree", rows.len(), move |range, _window, _cx| {
            let mut items = vec![];
            for i in range {
                let (depth, name, rel, is_dir) = &rows[i];
                let is_active = active_rel.as_deref() == Some(rel.as_str());
                let xpad = 8.0 + *depth as f32 * INDENT;
                let mut row = row_el(&th, is_active, ("tree-row", i)).pl(px(xpad));
                if *is_dir {
                    let open = expanded.contains(rel);
                    row = row.child(twistie_el(open, &th));
                    let col = changed_dirs.get(rel).map(|s| th.status(*s)).unwrap_or(th.text_ui);
                    row = row.child(div().ml(px(4.)).text_size(px(13.)).text_color(col).truncate().min_w_0().child(SharedString::from(name.clone())));
                    if changed_dirs.contains_key(rel) {
                        row = row.child(div().ml_auto().flex_none().w(px(6.)).h(px(6.)).rounded_full().bg(gpui::Hsla { a: col.a * 0.85, ..col }));
                    }
                    let key = rel.clone();
                    let t = app_t.clone();
                    row = row.on_click(move |_, _, cx| {
                        let _ = t.update(cx, |a, cx| {
                            a.tree.toggle(key.clone());
                            cx.notify();
                        });
                    });
                    let (key, t) = (rel.clone(), app_t.clone());
                    row = row.on_mouse_down(gpui::MouseButton::Right, move |ev, _, cx| {
                        cx.stop_propagation();
                        let _ = t.update(cx, |a, cx| a.open_tree_menu(key.clone(), true, open, ev.position, cx));
                    });
                } else {
                    let (g, gc) = file_icon(name);
                    row = row.child(div().w(px(24.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(g, 15.0, gc)));
                    let st = status.get(&root_dir.join(rel)).copied();
                    let col = st.map(|s| th.status(s)).unwrap_or(th.text_ui);
                    row = row.child(div().text_size(px(13.)).text_color(col).truncate().min_w_0().child(SharedString::from(name.clone())));
                    if let Some(s) = st {
                        row = row.child(div().ml_auto().flex_none().pr(px(8.)).text_size(px(12.)).text_color(col).child(s.to_string()));
                    }
                    let click = open_action(&app_t, root_dir.join(rel), None, 0);
                    row = row.on_click(click);
                    let (key, t) = (rel.clone(), app_t.clone());
                    row = row.on_mouse_down(gpui::MouseButton::Right, move |ev, _, cx| {
                        cx.stop_propagation();
                        let _ = t.update(cx, |a, cx| a.open_tree_menu(key.clone(), false, false, ev.position, cx));
                    });
                    if !menu_open {
                        let tip = rel.clone();
                        let th_tip = th.clone();
                        row = row.tooltip(move |_, cx| crate::app::tooltip_any(tip.clone(), th_tip.clone(), cx));
                    }
                }
                items.push(row);
            }
            items
        })
        .track_scroll(&scroll)
        .flex_1()
        .w_full();
        list.into_any_element()
    }
}

// ── outline ──────────────────────────────────────────────────────────────────

#[derive(Default)]
pub struct Outline {
    pub show_vars: bool,
    pub scroll: UniformListScrollHandle,
}

pub fn doc_symbols(doc: &Doc) -> Vec<Symbol> {
    symbols::scan_text(&doc.rel, doc.rope.lines().map(|l| l.to_string()))
}

/// The chain of symbols enclosing `line` (outermost first), using indentation for nesting.
pub fn enclosing(syms: &[Symbol], line: usize) -> Vec<Symbol> {
    let mut stack: Vec<&Symbol> = vec![];
    for s in syms.iter() {
        if s.line as usize > line {
            break;
        }
        if s.kind == Kind::Variable {
            continue;
        }
        while stack.last().is_some_and(|t| t.indent >= s.indent) {
            stack.pop();
        }
        stack.push(s);
    }
    stack.into_iter().cloned().collect()
}

impl Outline {
    pub fn element(&mut self, th: &Theme, syms: &[Symbol], cur_line: Option<usize>, path: Option<PathBuf>, app: &Entity<AppView>) -> AnyElement {
        let th = th.clone();
        let list: Vec<Symbol> = syms.iter().filter(|s| self.show_vars || s.kind != Kind::Variable || s.indent == 0).cloned().collect();
        if list.is_empty() {
            let msg = if path.is_none() { "The active editor cannot provide outline information." } else { "No symbols found in document." };
            return div().pt(px(6.)).pl(px(20.)).text_size(px(12.5)).text_color(th.faint).child(msg.to_string()).into_any_element();
        }
        let here = cur_line.and_then(|cl| list.iter().rposition(|s| s.line as usize <= cl));
        let mut indents: Vec<u16> = list.iter().map(|s| s.indent).collect();
        indents.sort_unstable();
        indents.dedup();
        let app_t = app.clone();
        let scroll = self.scroll.clone();
        let path = path.unwrap_or_default();
        uniform_list("outline", list.len(), move |range, _w, _cx| {
            let mut items = vec![];
            for i in range {
                let s = &list[i];
                let depth = indents.iter().position(|&d| d == s.indent).unwrap_or(0).min(6);
                let (g, c) = symbol_icon(s.kind);
                let mut row = row_el(&th, Some(i) == here, ("outline-row", i)).pl(px(10. + 16. + depth as f32 * INDENT));
                row = row
                    .child(div().w(px(20.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(g, 15.0, c)))
                    .child(div().text_size(px(13.)).text_color(th.text_ui).truncate().min_w_0().child(SharedString::from((*s.name).to_string())));
                let click = open_action(&app_t, path.clone(), Some(s.line as usize), s.col as usize);
                row = row.on_click(click);
                items.push(row);
            }
            items
        })
        .track_scroll(&scroll)
        .flex_1()
        .w_full()
        .into_any_element()
    }
}

// ── project search ───────────────────────────────────────────────────────────

type SearchResult = Result<(Vec<Hit>, bool), String>;

pub struct Search {
    root: PathBuf,
    pub input: Entity<TextInput>,
    query_owned: String,
    regex: bool,
    case: bool,
    word: bool,
    results: Vec<Hit>,
    truncated: bool,
    error: Option<String>,
    running: Option<Receiver<SearchResult>>,
    last_sent: String,
    pub focus_pending: bool,
    collapsed: HashSet<Arc<str>>,
    edited_at: Option<std::time::Instant>,
    pub scroll: UniformListScrollHandle,
    /// How each result block looks (dedent, syntax colours), by the index of
    /// its first line in `results`. Filled for blocks as they scroll into
    /// view; emptied when the results change.
    looks: Rc<RefCell<HashMap<usize, Rc<BlockLook>>>>,
}

/// A result block's display: the indent its lines share (left out) and
/// their syntax colours.
struct BlockLook {
    dedent: usize,
    toks: Vec<crate::syntax::LineToks>,
}

impl Search {
    pub fn new(root: &Path, cx: &mut Context<AppView>) -> Self {
        let input = cx.new(|cx| {
            let mut t = TextInput::new(cx);
            t.placeholder = "Search".into();
            t
        });
        Search {
            root: root.to_path_buf(),
            input,
            query_owned: String::new(),
            regex: false,
            case: false,
            word: false,
            results: vec![],
            truncated: false,
            error: None,
            running: None,
            last_sent: String::new(),
            focus_pending: false,
            collapsed: HashSet::new(),
            edited_at: None,
            scroll: UniformListScrollHandle::new(),
            looks: Rc::default(),
        }
    }

    pub fn query(&self, cx: &GpuiApp) -> String {
        self.input.read(cx).content.to_string()
    }

    pub fn set_query(&self, q: &str, cx: &mut Context<AppView>) {
        let q = q.to_string();
        self.input.update(cx, |t, cx| t.set_content(q, cx));
    }

    pub fn set_word(&mut self, w: bool) {
        self.word = w;
    }

    pub fn word_flag(&self) -> bool {
        self.word
    }

    pub fn style_input(&self, th: &Theme, cx: &mut Context<AppView>) {
        self.input.update(cx, |t, cx| {
            t.set_style(th.text, th.faint, th.selection, th.cursor, 13.0, gpui::font(crate::icons::UI_FAMILY).family);
            cx.notify();
        });
    }

    pub fn on_input_changed(&mut self) {
        self.edited_at = Some(std::time::Instant::now());
    }

    /// Sync query_owned from the input entity; returns true if it changed.
    pub fn sync_query(&mut self, cx: &GpuiApp) -> bool {
        let q = self.query(cx);
        if q != self.query_owned {
            self.query_owned = q;
            self.edited_at = Some(std::time::Instant::now());
            // focus_pending (⌘⇧F with selection) should run immediately
            if self.focus_pending {
                self.focus_pending = false;
                self.start();
            }
            true
        } else {
            false
        }
    }

    pub fn run(&mut self, query: &str, word: bool) {
        self.set_word(word);
        self.query_owned = query.to_string();
        self.start();
    }

    /// Run `query` exactly as ⌘⇧F global search would by default — fixed-string,
    /// smart-case substring, all toggles off — regardless of the toggles left
    /// over from a previous search. This is the go-to-definition fallback, so
    /// its results match a global search for the same word by construction.
    pub fn run_global(&mut self, query: &str, cx: &mut Context<AppView>) {
        self.regex = false;
        self.case = false;
        // Keep the input in sync: `sync_query` overwrites `query_owned` from
        // the input on the next pump, which would clobber a programmatic run.
        self.set_query(query, cx);
        self.run(query, false);
    }

    fn start(&mut self) {
        self.last_sent = self.key();
        let q = self.query_owned.clone();
        if q.is_empty() {
            self.results.clear();
            self.looks.borrow_mut().clear();
            self.running = None;
            return;
        }
        let (tx, rx) = channel();
        let root = self.root.clone();
        let opts = SearchOpts { regex: self.regex, case: self.case, word: self.word };
        std::thread::spawn(move || {
            let _ = tx.send(symbols::search(&root, &q, &opts, 5000));
        });
        self.running = Some(rx);
    }

    fn key(&self) -> String {
        format!("{}\u{0}{}{}{}", self.query_owned, self.regex, self.case, self.word)
    }

    /// Pump results + debounce. Returns true if state changed.
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.running
            && let Ok(r) = rx.try_recv()
        {
            self.running = None;
            changed = true;
            match r {
                Ok((hits, trunc)) => {
                    self.results = hits;
                    self.looks.borrow_mut().clear();
                    self.truncated = trunc;
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(t) = self.edited_at
            && t.elapsed().as_millis() > 300
        {
            self.edited_at = None;
            if self.key() != self.last_sent && self.query_owned.chars().count() >= 2 {
                self.start();
                changed = true;
            }
        }
        changed
    }

    pub fn element(&mut self, th: &Theme, syntax: &Arc<crate::syntax::Syntax>, app: &Entity<AppView>, cx: &GpuiApp) -> AnyElement {
        // keep query_owned in sync with the input entity
        let q = self.query(cx);
        if q != self.query_owned {
            self.query_owned = q;
        }
        let th = th.clone();
        let mut counts: HashMap<Arc<str>, usize> = HashMap::new();
        for h in &self.results {
            // Badge counts matched lines, not context lines.
            if !h.spans.is_empty() {
                *counts.entry(h.path.clone()).or_insert(0) += 1;
            }
        }
        let mut rows: Vec<(bool, usize)> = vec![];
        let mut last: Option<&Arc<str>> = None;
        for (i, h) in self.results.iter().enumerate() {
            if last != Some(&h.path) {
                rows.push((true, i));
                last = Some(&h.path);
            }
            if !self.collapsed.contains(&h.path) {
                rows.push((false, i));
            }
        }
        let results = self.results.clone();
        let collapsed = self.collapsed.clone();
        let app_t = app.clone();
        let scroll = self.scroll.clone();
        let root = self.root.clone();
        let th_after = th.clone();
        let mono = crate::icons::mono_family();
        let looks = self.looks.clone();
        let syntax = syntax.clone();
        let list = uniform_list("search-results", rows.len(), move |range, _w, _cx| {
            let mut items = vec![];
            let start = range.start;
            for (n, &(header, i)) in rows[range].iter().enumerate() {
                let h = &results[i];
                // Last row of this file's group gets a hairline separator so
                // files don't run into each other. Drawn absolutely inside the
                // row to keep uniform_list's fixed row height intact.
                let group_end = rows.get(start + n + 1).is_some_and(|r| r.0);
                if header {
                    let open = !collapsed.contains(&h.path);
                    let (dir, name) = h.path.rsplit_once('/').unwrap_or(("", &h.path));
                    let (g, gc) = file_icon(name);
                    let n = counts.get(&h.path).copied().unwrap_or(0).to_string();
                    let hover = th.hover;
                    // File header: a distinct band so each file block starts visibly.
                    let mut row = div().id(("search-head", i)).relative().h(px(SEARCH_ROW_H)).w_full().flex().items_center().flex_none().rounded(px(5.)).px(px(6.)).bg(th.list_sel).hover(move |this| this.bg(hover));
                    row = row
                        .child(twistie_el(open, &th))
                        .child(div().w(px(24.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(g, 15.0, gc)))
                        .child(div().text_size(px(13.)).text_color(th.text_ui).flex_none().child(name.to_string()))
                        .child(div().ml(px(6.)).text_size(px(12.)).text_color(th.faint).truncate().child(dir.to_string()))
                        .child(
                            div()
                                .ml_auto()
                                .flex_none()
                                .mr(px(8.))
                                .px(px(6.))
                                .h(px(16.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .bg(th.list_sel)
                                .text_size(px(11.))
                                .text_color(th.text_ui)
                                .child(n),
                        );
                    let path = h.path.clone();
                    let t = app_t.clone();
                    row = row.on_click(move |_, _, cx| {
                        let _ = t.update(cx, |a, cx| {
                            a.search.toggle_collapsed(path.clone());
                            cx.notify();
                        });
                    });
                    if group_end {
                        let bc = th.border_strong;
                        row = row.child(div().absolute().left(px(0.)).right(px(0.)).bottom(px(0.)).h(px(1.)).bg(bc));
                    }
                    items.push(row);
                } else {
                    // The block this line is in: its shared indent is left out
                    // and its lines are highlighted together (once).
                    let same = |j: usize| results[j].path == h.path && results[j].block == h.block;
                    let mut b0 = i;
                    while b0 > 0 && same(b0 - 1) {
                        b0 -= 1;
                    }
                    let look = looks.borrow().get(&b0).cloned();
                    let look = look.unwrap_or_else(|| {
                        let mut b1 = i + 1;
                        while b1 < results.len() && same(b1) {
                            b1 += 1;
                        }
                        let lines: Vec<&str> = results[b0..b1].iter().map(|r| r.text.as_str()).collect();
                        let toks = if syntax.ready() { syntax.highlight_lines(&h.path, &lines) } else { None };
                        let look = Rc::new(BlockLook { dedent: block_dedent(lines.iter().copied()), toks: toks.clone().unwrap_or_default() });
                        // Not cached before the syntax set has loaded, so colours follow once it has.
                        if syntax.ready() {
                            looks.borrow_mut().insert(b0, look.clone());
                        }
                        look
                    });
                    let toks = look.toks.get(i - b0);
                    let runs = hit_runs(&h.text, look.dedent, toks.map(|t| t.as_slice()), &h.spans);
                    // Line-number gutter + monospace text. Context lines (no
                    // spans) are dimmed so the matched lines stand out.
                    let is_match = !h.spans.is_empty();
                    let base_col = if is_match { th.text_ui } else { th.faint };
                    let gut_col = if is_match { th.lnum } else { th.fainter };
                    let hover = th.hover;
                    let mut row = div().id(("search-hit", i)).relative().h(px(SEARCH_ROW_H)).w_full().flex().items_center().flex_none().rounded(px(5.)).px(px(6.)).hover(move |this| this.bg(hover));
                    row = row.child(
                        div().w(px(40.)).flex_none().pr(px(8.)).text_size(px(11.5)).text_color(gut_col).text_align(gpui::TextAlign::Right).font_family(mono.clone()).child((h.line + 1).to_string()),
                    );
                    let mut inner = div().flex().items_center().min_w_0().flex_1().overflow_hidden().font_family(mono.clone());
                    for run in runs {
                        // Syntax colours; context lines are dimmed so matched lines stand out.
                        let col = match run.color {
                            Some(c) if is_match => c,
                            Some(c) => crate::theme::mul_alpha(c, 0.55),
                            None => base_col,
                        };
                        let mut seg = div().flex_none().whitespace_nowrap().text_size(px(12.5)).child(run.text);
                        seg = if run.hot { seg.bg(th.find_match).rounded(px(2.)).text_color(th.text) } else { seg.text_color(col) };
                        inner = inner.child(seg);
                    }
                    row = row.child(inner);
                    let click = open_action(&app_t, root.join(&*h.path), Some(h.line as usize), h.col as usize);
                    row = row.on_click(click);
                    let tip = format!("{}:{}", h.path, h.line + 1);
                    let th_tip = th.clone();
                    row = row.tooltip(move |_, cx| crate::app::tooltip_any(tip.clone(), th_tip.clone(), cx));
                    if group_end {
                        // Strong separator closing a file block.
                        let bc = th.border_strong;
                        row = row.child(div().absolute().left(px(0.)).right(px(0.)).bottom(px(0.)).h(px(1.)).bg(bc));
                    } else if rows.get(start + n + 1).is_some_and(|&(_, j)| results[j].block != results[i].block) {
                        // Separator between context blocks only: lines of one
                        // match's surrounding context stay visually connected.
                        let bc = crate::theme::mul_alpha(th.border, 0.8);
                        row = row.child(div().absolute().left(px(0.)).right(px(0.)).bottom(px(0.)).h(px(1.)).bg(bc));
                    }
                    items.push(row);
                }
            }
            items
        })
        .track_scroll(&scroll)
        .flex_1()
        .w_full();

        let mut seen = HashSet::new();
        let nfiles = self.results.iter().filter(|h| seen.insert(h.path.clone())).count();
        // Count matched lines, not the context lines around them.
        let nmatches = self.results.iter().filter(|h| !h.spans.is_empty()).count();
        let (status, status_col) = if self.running.is_some() {
            ("Searching…".to_string(), th_after.faint)
        } else if let Some(e) = &self.error {
            (e.clone(), th_after.red)
        } else if self.query_owned.is_empty() {
            (String::new(), th_after.faint)
        } else if self.results.is_empty() {
            ("No results found.".to_string(), th_after.faint)
        } else {
            (search_summary(nmatches, self.truncated, nfiles), th_after.faint)
        };

        let app_s = app.clone();
        let toggles = [
            (icons::CASE_SENSITIVE, "Match Case", self.case),
            (icons::WHOLE_WORD, "Match Whole Word", self.word),
            (icons::REGEX, "Use Regular Expression", self.regex),
        ];
        // Toolbar: query input + option toggles on the left, status/count on the
        // right. The input is width-capped so it doesn't stretch across the pane.
        let mut head = div().flex().items_center().gap(px(6.)).px(px(14.)).pt(px(10.)).pb(px(8.)).flex_none();
        head = head.child(
            div()
                .flex_1()
                .min_w_0()
                .max_w(px(520.))
                .overflow_hidden()
                .h(px(28.))
                .flex()
                .items_center()
                .px(px(8.))
                .rounded(px(6.))
                .bg(th_after.input)
                .border_1()
                .border_color(th_after.border)
                .child(self.input.clone()),
        );
        for (idx, (g, tip, on)) in toggles.iter().enumerate() {
            let t = app_s.clone();
            let idx = idx;
            let on = *on;
            let tip = tip.to_string();
            let th2 = th_after.clone();
            head = head.child(
                div()
                    .id(("search-toggle", idx))
                    .w(px(26.))
                    .h(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .when(on, |this| this.border_1().border_color(th2.accent).bg(crate::theme::mul_alpha(th2.accent, 0.25)))
                    .child(icons::icon_el(*g, 16.0, if on { th_after.text } else { th_after.dim }))
                    .on_click(move |_, _, cx| {
                        let _ = t.update(cx, |a, cx| {
                            match idx {
                                0 => a.search.case = !a.search.case,
                                1 => a.search.word = !a.search.word,
                                _ => a.search.regex = !a.search.regex,
                            }
                            a.search.start();
                            cx.notify();
                        });
                    })
                    .tooltip(move |_, cx| crate::app::tooltip_any(tip.clone(), th2.clone(), cx)),
            );
        }
        if !status.is_empty() {
            head = head.child(div().ml_auto().flex_none().pl(px(8.)).text_size(px(12.)).text_color(status_col).child(status));
        }

        // Empty states: a centered hint instead of a stretched-out empty list.
        let empty_msg = if self.query_owned.is_empty() {
            Some("Type at least two characters to search the project.")
        } else if self.error.is_none() && self.running.is_none() && self.results.is_empty() {
            Some("No results found.")
        } else {
            None
        };
        let mut col = div().flex().flex_col().size_full().child(head);
        if let Some(msg) = empty_msg {
            col = col.child(div().flex_1().min_h_0().flex().items_center().justify_center().text_size(px(13.)).text_color(th_after.faint).child(msg));
        } else {
            col = col.child(list);
        }
        col.into_any_element()
    }

    pub fn toggle_collapsed(&mut self, path: Arc<str>) {
        if !self.collapsed.remove(&path) {
            self.collapsed.insert(path);
        }
    }

}

/// Leading whitespace (in chars) common to the non-blank lines of one result
/// block. It is left out when the block is shown, so the block keeps its
/// shape without the file's indentation.
fn block_dedent<'a>(lines: impl IntoIterator<Item = &'a str>) -> usize {
    lines.into_iter().filter(|l| !l.trim().is_empty()).map(|l| l.chars().take_while(|c| c.is_whitespace()).count()).min().unwrap_or(0)
}

/// A piece of a result line in one syntax colour, inside or outside a match.
#[derive(Debug, PartialEq)]
struct Run {
    text: String,
    color: Option<Hsla>,
    hot: bool,
}

/// Longest stretch of a result line shown (the row clips anyway).
const HIT_MAX_CHARS: usize = 400;

/// Split `text` from char `skip` on into runs of one syntax colour and match
/// state. `toks` are syntax runs by byte length, `spans` the match as char
/// ranges. Tabs show as four spaces.
fn hit_runs(text: &str, skip: usize, toks: Option<&[(u32, crate::syntax::Tok)]>, spans: &[(usize, usize)]) -> Vec<Run> {
    let mut runs: Vec<Run> = vec![];
    let (mut tok_i, mut tok_end) = (0usize, toks.and_then(|t| t.first()).map_or(usize::MAX, |t| t.0 as usize));
    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        if let Some(t) = toks {
            while bi >= tok_end && tok_i + 1 < t.len() {
                tok_i += 1;
                tok_end += t[tok_i].0 as usize;
            }
        }
        if ci < skip {
            continue;
        }
        if ci >= skip + HIT_MAX_CHARS {
            break;
        }
        let color = toks.and_then(|t| t.get(tok_i)).filter(|_| bi < tok_end).map(|t| t.1.color);
        let hot = spans.iter().any(|&(a, b)| ci >= a && ci < b);
        if !runs.last().is_some_and(|r| r.color == color && r.hot == hot) {
            runs.push(Run { text: String::new(), color, hot });
        }
        let r = runs.last_mut().unwrap();
        if ch == '\t' {
            r.text.push_str("    ");
        } else {
            r.text.push(ch);
        }
    }
    runs
}

/// "1 match in 1 file", "12+ matches in 3 files".
fn search_summary(matches: usize, truncated: bool, files: usize) -> String {
    let (m, f) = (if matches == 1 && !truncated { "match" } else { "matches" }, if files == 1 { "file" } else { "files" });
    format!("{matches}{} {m} in {files} {f}", if truncated { "+" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::{Run, block_dedent, hit_runs};
    use crate::syntax::Tok;
    use gpui::{Hsla, hsla};

    #[test]
    fn result_blocks_keep_their_shape_without_the_files_indent() {
        assert_eq!(block_dedent(["    if x:", "        y()", "", "    z()"]), 4);
        assert_eq!(block_dedent(["x", "  y"]), 0);
        assert_eq!(block_dedent(["\t\tif x {", "\t\t\ty"]), 2);
        assert_eq!(block_dedent(["", "   "]), 0);
    }

    #[test]
    fn result_lines_are_split_into_syntax_and_match_runs() {
        let (a, b): (Hsla, Hsla) = (hsla(0., 0., 0.8, 1.), hsla(0.6, 0.5, 0.6, 1.));
        let t = |color| Tok { color, bold: false, italic: false };
        // "    let x = 1;": indent (a), `let` (b), rest (a); the match is `x`.
        let toks = [(4, t(a)), (3, t(b)), (7, t(a))];
        let run = |s: &str, c: Option<Hsla>, hot| Run { text: s.into(), color: c, hot };
        assert_eq!(
            hit_runs("    let x = 1;", 4, Some(&toks), &[(8, 9)]),
            vec![run("let", Some(b), false), run(" ", Some(a), false), run("x", Some(a), true), run(" = 1;", Some(a), false)]
        );
        // Kept indentation and inner tabs show as spaces; no tokens yet.
        assert_eq!(hit_runs("\t\tif\tx", 1, None, &[]), vec![run("    if    x", None, false)]);
        // Char-based spans on multi-byte text.
        assert_eq!(hit_runs("é = 1", 0, None, &[(0, 1)]), vec![run("é", None, true), run(" = 1", None, false)]);
    }

    #[test]
    fn search_summary_counts_read_naturally() {
        use super::search_summary;
        assert_eq!(search_summary(1, false, 1), "1 match in 1 file");
        assert_eq!(search_summary(2, false, 1), "2 matches in 1 file");
        assert_eq!(search_summary(1, true, 1), "1+ matches in 1 file");
        assert_eq!(search_summary(40, false, 3), "40 matches in 3 files");
    }
}

//! Branch review: the change list (commits since merge-base + staged + unstaged + untracked)
//! and a full-file diff view, ported from the git-review TUI.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use gpui::{
    AnyElement, App as GpuiApp, Bounds, Context, Element, ElementId,
    Entity, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    PaintQuad, Pixels, Point, SharedString, ShapedLine, Style,
    ContentMask, TextRun, UniformListScrollHandle, Window, div, fill, font, point, prelude::*, px, quad,
    relative, size, uniform_list,
};

use crate::app::AppView;
use crate::diff::{self, FileDiff, Kind};
use crate::editor::{MM_LINE_H, MM_W, Marker, MmBand, metrics, minimap_band_quad, minimap_first, minimap_scroll_for, minimap_slider, minimap_text};
use crate::git::Repo;
use crate::icons;
use crate::input::{InputEvent, TextInput};
use crate::syntax::Syntax;
use crate::theme::{Col, Theme, mul_alpha};

#[derive(Clone)]
pub enum ReviewAction {
    OpenDiff(usize),
    OpenInEditor { rel: String, line: usize },
}

enum Msg {
    Repo(Result<Repo, String>),
    Diff { generation: u64, path: String, fd: Arc<FileDiff> },
}

pub struct Review {
    pub root: PathBuf,
    pub repo: Option<Repo>,
    pub error: Option<String>,
    pub base_input: Entity<TextInput>,
    base: Option<String>,
    refreshing: bool,
    /// Cached diffs, tagged with the repo generation they were loaded for. A stale
    /// entry stays visible until its replacement arrives, so refreshing never blanks
    /// the diff pane.
    cache: HashMap<String, (u64, Arc<FileDiff>)>,
    pending: HashSet<String>,
    /// Session-wide monotonic generation counter. Each new Repo gets the next
    /// value, so every Repo instance — not just the first one — invalidates
    /// in-flight diffs and stale cache entries.
    genc: u64,
    markers: HashMap<String, Arc<HashMap<usize, Marker>>>,
    viewed: HashMap<String, String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    syntax: Arc<Syntax>,
    // diff view state
    pub current: Option<usize>,
    /// Show the working file editor inside the review pane instead of the
    /// diff. Off by default: a file opens as its diff, and `i` (or the
    /// toolbar, or a double-click) switches to editing it.
    pub editing: bool,
    pub scroll_y: f32,
    pub scroll_x: f32,
    pub active: Option<usize>,
    pending_at_last: bool,
    pending_hunk: Option<usize>,
    pub last_first: usize,
    pub last_bounds: Option<Bounds<Pixels>>,
    pub last_line_h: f32,
    pub last_char_w: f32,
    pub last_gutter_w: f32,
    /// Where the diff's minimap was last painted, and whether it is being dragged.
    pub last_minimap: Option<Bounds<Pixels>>,
    pub dragging_minimap: bool,
    // change tree
    collapsed: HashSet<String>,
    order: Vec<usize>,
    tree: CDir,
    pub scroll: UniformListScrollHandle,
    _base_sub: gpui::Subscription,
}

/// A folder in the change tree; files are indices into `Repo::entries`.
#[derive(Default, Clone)]
struct CDir {
    dirs: BTreeMap<String, CDir>,
    files: Vec<usize>,
    count: usize,
}

enum CRow {
    Dir { depth: usize, label: String, key: String, count: usize, viewed: usize },
    File { depth: usize, idx: usize },
}

impl CDir {
    fn build(entries: &[crate::git::FileEntry]) -> CDir {
        let mut root = CDir::default();
        for (i, e) in entries.iter().enumerate() {
            let parts: Vec<&str> = e.path.split('/').collect();
            let mut d = &mut root;
            d.count += 1;
            for p in &parts[..parts.len() - 1] {
                d = d.dirs.entry(p.to_string()).or_default();
                d.count += 1;
            }
            d.files.push(i);
        }
        root.sort(entries);
        root
    }

    fn sort(&mut self, entries: &[crate::git::FileEntry]) {
        let name = |i: &usize| entries[*i].path.rsplit('/').next().unwrap_or("").to_lowercase();
        self.files.sort_by_key(name);
        for d in self.dirs.values_mut() {
            d.sort(entries);
        }
    }

    /// Single-child folder chains collapse into one row ("src/ui"), like the file tree.
    fn compact<'a>(&'a self, name: &str, prefix: &str) -> (String, String, &'a CDir) {
        let (mut label, mut key, mut d) = (name.to_string(), format!("{prefix}{name}/"), self);
        while d.files.is_empty() && d.dirs.len() == 1 {
            let (n2, c2) = d.dirs.iter().next().unwrap();
            label = format!("{label}/{n2}");
            key = format!("{key}{n2}/");
            d = c2;
        }
        (label, key, d)
    }

    /// Folders first (case-insensitive), then files.
    fn walk(&self, depth: usize, prefix: &str, collapsed: Option<&HashSet<String>>, viewed: &dyn Fn(usize) -> bool, out: &mut Vec<CRow>) {
        let mut names: Vec<&String> = self.dirs.keys().collect();
        names.sort_by_key(|n| n.to_lowercase());
        for name in names {
            let (label, key, d) = self.dirs[name].compact(name, prefix);
            let mut seen = 0;
            d.each_file(&mut |i| seen += viewed(i) as usize);
            out.push(CRow::Dir { depth, label, key: key.clone(), count: d.count, viewed: seen });
            if !collapsed.is_some_and(|c| c.contains(&key)) {
                d.walk(depth + 1, &key, collapsed, viewed, out);
            }
        }
        for &i in &self.files {
            out.push(CRow::File { depth, idx: i });
        }
    }

    fn each_file(&self, f: &mut dyn FnMut(usize)) {
        for d in self.dirs.values() {
            d.each_file(f);
        }
        for &i in &self.files {
            f(i);
        }
    }
}

impl Review {
    pub fn new(root: &Path, base: Option<String>, syntax: Arc<Syntax>, cx: &mut Context<AppView>) -> Review {
        let (tx, rx) = channel();
        let base_input = cx.new(|cx| TextInput::new(cx));
        let _base_sub = cx.subscribe(&base_input, |app: &mut AppView, _, ev, cx| {
            if matches!(ev, InputEvent::Enter) {
                app.apply_review_base(cx);
            }
        });
        let mut r = Review {
            root: root.to_path_buf(),
            repo: None,
            error: None,
            base_input,
            base,
            refreshing: false,
            cache: HashMap::new(),
            pending: HashSet::new(),
            genc: 0,
            markers: HashMap::new(),
            viewed: HashMap::new(),
            tx,
            rx,
            syntax,
            current: None,
            editing: false,
            scroll_y: 0.0,
            scroll_x: 0.0,
            active: None,
            pending_at_last: false,
            pending_hunk: None,
            last_first: 0,
            last_bounds: None,
            last_line_h: 20.0,
            last_char_w: 7.0,
            last_gutter_w: 40.0,
            last_minimap: None,
            dragging_minimap: false,
            collapsed: HashSet::new(),
            order: vec![],
            tree: CDir::default(),
            scroll: UniformListScrollHandle::new(),
            _base_sub,
        };
        r.refresh();
        r
    }

    pub fn style_base_input(&self, th: &Theme, cx: &mut Context<AppView>) {
        self.base_input.update(cx, |t, cx| {
            t.set_style(th.text, th.faint, th.selection, th.cursor, 13.0, font(crate::icons::UI_FAMILY).family);
            cx.notify();
        });
    }

    pub fn base_text(&self, cx: &GpuiApp) -> String {
        self.base_input.read(cx).content.to_string()
    }

    pub fn set_base_text(&self, s: &str, cx: &mut Context<AppView>, notify: bool) {
        if notify {
            let s = s.to_string();
            self.base_input.update(cx, |t, cx| t.set_content(s, cx));
        } else {
            let s = s.to_string();
            self.base_input.update(cx, |t, cx| {
                t.content = s.into();
                cx.notify();
            });
        }
    }

    pub fn apply_base(&mut self, cx: &mut Context<AppView>) {
        let b = self.base_text(cx).trim().to_string();
        self.base = (!b.is_empty()).then_some(b);
        self.refreshing = false;
        self.refresh();
    }

    pub fn refresh(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let (root, base, tx) = (self.root.clone(), self.base.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let r = Repo::open(&root, base).map_err(|e| e.to_string());
            let _ = tx.send(Msg::Repo(r));
        });
    }

    /// Drain background results. Call once per frame (via the app ticker).
    pub fn pump(&mut self) -> bool {
        let mut any = false;
        while let Ok(m) = self.rx.try_recv() {
            any = true;
            match m {
                Msg::Repo(Ok(mut repo)) => {
                    // Stamp with a session-wide generation: Repo::open always
                    // restarts its own counter at 1, which would make every
                    // repo look identical and defeat the staleness checks.
                    self.genc += 1;
                    repo.generation = self.genc;
                    let keep = self.current.and_then(|i| self.repo.as_ref().map(|r| r.entries[i].path.clone()));
                    self.viewed = repo.load_viewed();
                    self.current = keep.and_then(|p| repo.entries.iter().position(|e| e.path == p));
                    self.tree = CDir::build(&repo.entries);
                    let mut rows = vec![];
                    self.tree.walk(0, "", None, &|_| false, &mut rows);
                    self.order = rows.iter().filter_map(|r| if let CRow::File { idx, .. } = r { Some(*idx) } else { None }).collect();
                    let live: HashSet<String> = repo.entries.iter().map(|e| e.path.clone()).collect();
                    self.repo = Some(repo);
                    self.error = None;
                    self.refreshing = false;
                    // Keep old diffs (tagged with the previous generation) on screen
                    // while their replacements load.
                    self.cache.retain(|path, _| live.contains(path));
                    self.pending.clear();
                    self.markers.clear();
                    // Reload the diff that was open before the refresh.
                    if let Some(cur) = self.current {
                        self.request(cur);
                    }
                }
                Msg::Repo(Err(e)) => {
                    self.error = Some(e);
                    self.refreshing = false;
                }
                Msg::Diff { generation, path, fd } => {
                    self.pending.remove(&path);
                    if self.repo.as_ref().is_some_and(|r| r.generation == generation) {
                        self.markers.insert(path.clone(), Arc::new(markers_for(&fd)));
                        let is_current = self.current.and_then(|i| self.repo.as_ref().map(|r| r.entries[i].path == path)).unwrap_or(false);
                        // If a diff for this file is already on screen, swap it in place
                        // instead of re-seeding the hunk/scroll state.
                        let had = self.cache.contains_key(&path);
                        self.cache.insert(path, (generation, fd.clone()));
                        if is_current && !had {
                            self.on_current_loaded(&fd);
                        }
                    }
                }
            }
        }
        any
    }

    fn request(&mut self, idx: usize) {
        let Some(repo) = &self.repo else { return };
        let e = repo.entries[idx].clone();
        let fresh = self.cache.get(&e.path).is_some_and(|(generation, _)| *generation == repo.generation);
        if fresh || !self.pending.insert(e.path.clone()) {
            return;
        }
        let (top, mb, generation) = (repo.top.clone(), repo.mb.clone(), repo.generation);
        let (tx, syn) = (self.tx.clone(), self.syntax.clone());
        std::thread::spawn(move || {
            let fd = diff::load(&top, &mb, &e, &syn);
            let _ = tx.send(Msg::Diff { generation, path: e.path, fd: Arc::new(fd) });
        });
    }

    /// Gutter markers for an open file, by workspace-relative path (repo-relative here).
    pub fn markers_for_path(&mut self, abs: &Path) -> Option<Arc<HashMap<usize, Marker>>> {
        let repo = self.repo.as_ref()?;
        let rel = abs.strip_prefix(&repo.top).ok()?.to_string_lossy().into_owned();
        if let Some(m) = self.markers.get(&rel) {
            return Some(m.clone());
        }
        let idx = repo.entries.iter().position(|e| e.path == rel)?;
        self.request(idx);
        None
    }

    /// A file was saved: its diff (and possibly the file list) changed.
    pub fn file_saved(&mut self) {
        self.refresh();
    }

    /// Whether `p` is on the diff's minimap.
    pub fn on_minimap(&self, p: Point<Pixels>) -> bool {
        self.last_minimap.is_some_and(|r| r.contains(&p))
    }

    /// Scroll the diff (of `n_rows` rows) so the row at height `p.y` of its
    /// minimap is centred. `p` may be outside the minimap while dragging.
    pub fn minimap_scroll_to(&mut self, p: Point<Pixels>, n_rows: usize) {
        let (Some(mm), Some(b)) = (self.last_minimap, self.last_bounds) else { return };
        let line_h = self.last_line_h.max(1.0);
        let n = n_rows.max(1);
        let cap = (f32::from(mm.bottom() - mm.top()) / MM_LINE_H).floor().max(1.0) as usize;
        let max_y = (n as f32 - 3.0).max(0.0) * line_h;
        let view_lines = (f32::from(b.bottom() - b.top()) / line_h).floor().max(1.0) as usize;
        let mm_first = minimap_first(n, cap, self.scroll_y, max_y);
        self.scroll_y = minimap_scroll_for(f32::from(p.y - mm.top()), mm_first, view_lines, line_h, max_y);
    }

    pub fn is_viewed(&self, idx: usize) -> bool {
        let Some(repo) = &self.repo else { return false };
        let e = &repo.entries[idx];
        self.viewed.get(&e.path).is_some_and(|s| *s == repo.stamp(e))
    }

    pub fn toggle_viewed(&mut self, idx: usize) {
        let Some(repo) = &self.repo else { return };
        let e = &repo.entries[idx];
        if self.is_viewed(idx) {
            self.viewed.remove(&e.path);
        } else {
            self.viewed.insert(e.path.clone(), repo.stamp(e));
        }
        repo.save_viewed(&self.viewed);
    }

    pub fn status_of(&self, abs: &Path) -> Option<char> {
        let repo = self.repo.as_ref()?;
        let rel = abs.strip_prefix(&repo.top).ok()?.to_string_lossy();
        repo.entries.iter().find(|e| e.path == rel).map(|e| e.status)
    }

    pub fn statuses(&self) -> HashMap<PathBuf, char> {
        let Some(repo) = &self.repo else { return HashMap::new() };
        repo.entries.iter().map(|e| (repo.top.join(&e.path), e.status)).collect()
    }

    pub fn open(&mut self, idx: usize, at_last: bool) {
        self.current = Some(idx);
        self.scroll_y = 0.0;
        self.scroll_x = 0.0;
        self.active = None;
        self.pending_at_last = at_last;
        let path = self.repo.as_ref().map(|r| r.entries[idx].path.clone()).unwrap_or_default();
        // make sure the file is visible in the tree
        let mut acc = String::new();
        for seg in path.split('/').collect::<Vec<_>>().split_last().map(|(_, d)| d.to_vec()).unwrap_or_default() {
            acc.push_str(seg);
            acc.push('/');
            self.collapsed.remove(&acc);
        }
        let stale = self.repo.as_ref().zip(self.cache.get(&path)).is_some_and(|(repo, (generation, _))| *generation != repo.generation);
        if let Some((_, fd)) = self.cache.get(&path) {
            let fd = fd.clone();
            self.on_current_loaded(&fd);
            if stale {
                self.request(idx);
            }
        } else {
            self.request(idx);
        }
        // prefetch the neighbours (in tree order)
        if let Some(k) = self.order.iter().position(|&i| i == idx) {
            for j in [k + 1, k.wrapping_sub(1)] {
                if let Some(&e) = self.order.get(j) {
                    self.request(e);
                }
            }
        }
    }

    fn on_current_loaded(&mut self, fd: &FileDiff) {
        if fd.hunks.is_empty() {
            self.active = None;
            return;
        }
        let k = if self.pending_at_last { fd.hunks.len() - 1 } else { 0 };
        self.active = Some(k);
        self.pending_hunk = Some(k); // scrolled once line metrics are known
    }

    pub fn scroll_to_hunk(&mut self, fd: &FileDiff, k: usize, line_h: f32) {
        self.scroll_y = (fd.hunks[k] as f32 - 3.0).max(0.0) * line_h;
    }

    /// Apply a queued pending hunk scroll (called with known line height). Returns true if applied.
    pub fn apply_pending_hunk(&mut self, line_h: f32) -> bool {
        if let Some(k) = self.pending_hunk.take() {
            let Some(fd) = self.current_fd() else { return false };
            if k < fd.hunks.len() {
                self.scroll_to_hunk(&fd, k, line_h);
                return true;
            }
        }
        false
    }

    pub fn current_fd(&self) -> Option<Arc<FileDiff>> {
        let repo = self.repo.as_ref()?;
        let cur = self.current.filter(|&c| c < repo.entries.len())?;
        self.cache.get(&repo.entries[cur].path).map(|(_, fd)| fd.clone())
    }

    /// Next / previous file in tree order.
    pub fn step_file(&mut self, d: isize) -> Option<ReviewAction> {
        let cur = self.current.and_then(|c| self.order.iter().position(|&i| i == c)).map(|k| k as isize).unwrap_or(-1);
        let j = cur + d;
        (0..self.order.len() as isize).contains(&j).then(|| ReviewAction::OpenDiff(self.order[j as usize]))
    }

    pub fn next_unviewed(&self, cur: usize) -> Option<usize> {
        let n = self.order.len();
        let k = self.order.iter().position(|&i| i == cur)?;
        (k + 1..n).chain(0..k).map(|j| self.order[j]).find(|&i| !self.is_viewed(i))
    }

    pub fn visible_hunk(&self, fd: &FileDiff) -> isize {
        let line_h = self.last_line_h.max(1.0);
        let top = (self.scroll_y / line_h) as usize;
        let rows = self.last_bounds.map(|b| (f32::from(b.bottom() - b.top()) / line_h) as usize).unwrap_or(20);
        if let Some(a) = self.active
            && a < fd.hunks.len() && fd.hunks[a] >= top && fd.hunks[a] < top + rows {
                return a as isize;
            }
        fd.hunks.iter().filter(|&&s| s <= top + 3).count() as isize - 1
    }

    pub fn top_new_line(&self, fd: &Option<Arc<FileDiff>>) -> usize {
        let Some(fd) = fd else { return 0 };
        let top = self.last_first + 3;
        fd.lines.iter().skip(top.min(fd.lines.len())).find(|l| l.new > 0).map(|l| l.new as usize - 1).unwrap_or(0)
    }

    pub fn toggle_dir(&mut self, key: String) {
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
    }

    pub fn toggle_all_dirs(&mut self) {
        if self.collapsed.is_empty() {
            let mut keys = vec![];
            let mut rows = vec![];
            self.tree.walk(0, "", None, &|_| false, &mut rows);
            for r in rows {
                if let CRow::Dir { key, .. } = r {
                    keys.push(key);
                }
            }
            self.collapsed.extend(keys);
        } else {
            self.collapsed.clear();
        }
    }

    pub fn order_position(&self, idx: usize) -> Option<usize> {
        self.order.iter().position(|&i| i == idx)
    }

    pub fn first_entry(&self) -> Option<usize> {
        self.current.or_else(|| self.order.first().copied())
    }

    pub fn title(&self) -> String {
        match (self.current, &self.repo) {
            (Some(c), Some(r)) if c < r.entries.len() => {
                let p = &r.entries[c].path;
                format!("Δ {}", p.rsplit('/').next().unwrap_or(p))
            }
            _ => "Δ Review".into(),
        }
    }

    // ── change tree element ───────────────────────────────────────────────────────

    pub fn list_element(&mut self, th: &Theme, app: &Entity<AppView>, _cx: &GpuiApp) -> AnyElement {
        let th = th.clone();
        let Some(repo) = self.repo.clone() else {
            let mut col = div().flex().flex_col().size_full().child(title_row_el(&th, "Changes", "", &[], app, 0));
            match &self.error {
                Some(err) => {
                    let err = err.clone();
                    let t = app.clone();
                    col = col
                        .child(div().px(px(14.)).py(px(6.)).text_size(px(12.5)).text_color(th.red).child(err))
                        .child(
                            div().px(px(14.)).child(
                                div()
                                    .id("review-retry")
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(4.))
                                    .bg(th.list_sel)
                                    .text_size(px(12.5))
                                    .text_color(th.text)
                                    .cursor_pointer()
                                    .child("Retry")
                                    .on_click(move |_, _, cx| {
                                        let _ = t.update(cx, |a, cx| {
                                            a.review.refresh();
                                            cx.notify();
                                        });
                                    }),
                            ),
                        );
                }
                None => {
                    col = col.child(div().px(px(14.)).py(px(6.)).text_size(px(12.5)).text_color(th.faint).child("Loading git status…"));
                }
            }
            return col.into_any_element();
        };
        let adds: usize = repo.entries.iter().map(|e| e.added).sum();
        let dels: usize = repo.entries.iter().map(|e| e.deleted).sum();
        let seen = (0..repo.entries.len()).filter(|&i| self.is_viewed(i)).count();
        let all_open = self.collapsed.is_empty();
        let sub = format!("{seen}/{} viewed", repo.entries.len());
        let actions = [
            (icons::DIFF, "Open Changes"),
            (if all_open { icons::COLLAPSE_ALL } else { icons::EXPAND_ALL }, if all_open { "Collapse Folders" } else { "Expand Folders" }),
            (icons::REFRESH, "Refresh"),
        ];

        let mut col = div().flex().flex_col().size_full();
        col = col.child(title_row_el(&th, "Changes", &sub, &actions, app, 1));

        // branch → editable base, then the line counts
        let branch_row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .child(icons::icon_el(icons::GIT_BRANCH, 14.0, th.dim))
            .child(div().text_size(px(12.5)).text_color(th.text_ui).truncate().min_w_0().child(SharedString::from(repo.branch.clone())))
            .child(icons::icon_el(icons::ARROW_LEFT, 12.0, th.faint))
            .child(
                div()
                    .w(px(130.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .px(px(6.))
                    .rounded(px(4.))
                    .bg(th.input)
                    .border_1()
                    .border_color(th.border)
                    .child(self.base_input.clone()),
            );
        col = col.child(branch_row);
        let mut counts_row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(14.))
            .pt(px(2.))
            .child(div().text_size(px(12.)).text_color(th.git_added).child(format!("+{adds}")))
            .child(div().text_size(px(12.)).text_color(th.git_deleted).child(format!("−{dels}")))
            .child(div().text_size(px(12.)).text_color(th.faint).child(format!("in {} files", repo.entries.len())));
        if repo.dirty {
            counts_row = counts_row.child(div().text_size(px(12.)).text_color(th.faint).child("· incl. uncommitted"));
        }
        col = col.child(counts_row);
        col = col.child(div().mx(px(10.)).my(px(6.)).h(px(1.)).bg(th.border).flex_none());

        if repo.entries.is_empty() {
            return col
                .child(div().px(px(14.)).text_size(px(12.5)).text_color(th.faint).child(format!("No changes since {}", repo.base)))
                .into_any_element();
        }

        let mut rows = vec![];
        let viewed_set: HashSet<usize> = (0..repo.entries.len()).filter(|&i| self.is_viewed(i)).collect();
        self.tree.walk(0, "", Some(&self.collapsed), &|i| viewed_set.contains(&i), &mut rows);
        let row_items: Vec<RowItem> = rows
            .iter()
            .map(|r| match r {
                CRow::Dir { depth, label, key, count, viewed } => RowItem::Dir { depth: *depth, label: label.clone(), key: key.clone(), count: *count, viewed: *viewed },
                CRow::File { depth, idx } => RowItem::File { depth: *depth, idx: *idx },
            })
            .collect();
        let collapsed = self.collapsed.clone();
        let current = self.current;
        let entries = repo.entries.clone();
        let app_t = app.clone();
        let scroll = self.scroll.clone();
        let list = uniform_list("scm-tree", row_items.len(), move |range, _w, _cx| {
            let mut items = vec![];
            for row in &row_items[range] {
                match row {
                    RowItem::Dir { depth, label, key, count, viewed } => {
                        let xpad = 8.0 + *depth as f32 * 12.0;
                        let open = !collapsed.contains(key);
                        let done = viewed == count;
                        let mut r = div()
                            .id(format!("scm-dir-{key}"))
                            .h(px(crate::panels::ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .flex_none()
                            .pl(px(xpad))
                            .rounded(px(4.))
                            .hover(|this| this.bg(th.hover))
                            .child(div().w(px(16.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, 14.0, th.text_ui)))
                            .child(div().ml(px(4.)).text_size(px(13.)).text_color(if done { th.faint } else { th.text_ui }).truncate().min_w_0().child(SharedString::from(label.clone())));
                        if done {
                            r = r.child(div().ml_auto().flex_none().pr(px(12.)).child(icons::icon_el(icons::CHECK, 13.0, th.git_added)));
                        } else {
                            r = r.child(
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
                                    .text_size(px(11.5))
                                    .text_color(th.dim)
                                    .child(count.to_string()),
                            );
                        }
                        let t = app_t.clone();
                        let key = key.clone();
                        let key_tip = key.clone();
                        r = r.on_click(move |_, _, cx| {
                            let _ = t.update(cx, |a, cx| {
                                a.review.toggle_dir(key.clone());
                                cx.notify();
                            });
                        });
                        let tip = format!("{}  ·  {viewed}/{count} viewed", key_tip.trim_end_matches('/'));
                        let th2 = th.clone();
                        r = r.tooltip(move |_, cx| crate::app::tooltip_any(tip.clone(), th2.clone(), cx));
                        items.push(r);
                    }
                    RowItem::File { depth, idx } => {
                        let i = *idx;
                        let e = &entries[i];
                        let seen = viewed_set.contains(&i);
                        let xpad = 8.0 + *depth as f32 * 12.0;
                        let name = e.path.rsplit('/').next().unwrap_or(&e.path).to_string();
                        let (g, gc) = icons::file_icon(&name);
                        let name_col = if seen { th.faint } else { th.status(e.status) };
                        let mut r = div()
                            .id(("scm-file", i))
                            .h(px(crate::panels::ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .flex_none()
                            .pl(px(xpad))
                            .pr(px(4.))
                            .rounded(px(4.))
                            .cursor_pointer();
                        if current == Some(i) {
                            r = r.bg(th.list_sel);
                        } else {
                            let hover = th.hover;
                            r = r.hover(move |this| this.bg(hover));
                        }
                        r = r.child(div().w(px(24.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(g, 15.0, mul_alpha(gc, if seen { 0.5 } else { 1.0 }))));
                        let mut name_div = div().text_size(px(13.)).text_color(name_col).truncate().min_w_0().child(SharedString::from(name.clone()));
                        if seen {
                            name_div = name_div.line_through();
                        }
                        r = r.child(name_div);
                        // added/deleted counts (shown faintly at the right)
                        r = r.child(div().ml_auto().flex_none().text_size(px(11.5)).text_color(th.faint).child(format!("+{} −{}", e.added, e.deleted)));
                        // viewed checkbox
                        let t = app_t.clone();
                        let cb_col = if seen { th.git_added } else { th.dim };
                        r = r.child(
                            div()
                                .id(("scm-viewed", i))
                                .w(px(20.))
                                .h(px(20.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .hover(|this| this.bg(th.list_sel))
                                .child(icons::icon_el(icons::CHECK, 15.0, cb_col))
                                .on_mouse_down(gpui::MouseButton::Left, move |_ev, _, cx| {
                                    cx.stop_propagation();
                                    let _ = t.update(cx, |a, cx| {
                                        a.review.toggle_viewed(i);
                                        cx.notify();
                                    });
                                }),
                        );
                        r = r.child(div().flex_none().w(px(22.)).text_size(px(12.)).text_color(th.status(e.status)).child(e.status.to_string()));
                        // main click: open diff (double-click: open in editor) via mouse down counts
                        let t = app_t.clone();
                        let path = e.path.clone();
                        let i2 = i;
                        r = r.on_mouse_down(gpui::MouseButton::Left, move |ev, _, cx| {
                            let _ = t.update(cx, |a, cx| {
                                if ev.click_count >= 2 {
                                    let top = a.review.repo.as_ref().map(|r| r.top.clone()).unwrap_or_else(|| a.root_path().to_path_buf());
                                    a.open_path(&top.join(&path), Some(0), 0, true, cx);
                                } else {
                                    a.apply_review_action(ReviewAction::OpenDiff(i2), cx);
                                }
                            });
                        });
                        // right-click context menu
                        let t = app_t.clone();
                        let path = e.path.clone();
                        r = r.on_mouse_down(gpui::MouseButton::Right, move |ev, _, cx| {
                            let _ = t.update(cx, |a, cx| a.open_review_file_menu(i, path.clone(), ev.position, cx));
                        });
                        items.push(r);
                    }
                }
            }
            items
        })
        .track_scroll(&scroll)
        .flex_1()
        .w_full();
        col.child(list).into_any_element()
    }
}

#[derive(Clone)]
enum RowItem {
    Dir { depth: usize, label: String, key: String, count: usize, viewed: usize },
    File { depth: usize, idx: usize },
}

/// Gutter markers (0-based new-file line → marker) from a full-file diff.
fn markers_for(fd: &FileDiff) -> HashMap<usize, Marker> {
    let mut m = HashMap::new();
    for (k, &s) in fd.hunks.iter().enumerate() {
        let e = fd.hunk_ends[k];
        let block = &fd.lines[s..=e];
        let has_del = block.iter().any(|l| l.kind == Kind::Del);
        let adds: Vec<u32> = block.iter().filter(|l| l.kind == Kind::Add).map(|l| l.new).collect();
        if adds.is_empty() {
            // pure deletion: mark the following line
            if let Some(next) = fd.lines[e + 1..].iter().find(|l| l.new > 0) {
                m.insert(next.new as usize - 1, Marker::DeletedAbove);
            }
        } else {
            for n in adds {
                m.insert(n as usize - 1, if has_del { Marker::Modified } else { Marker::Added });
            }
        }
    }
    m
}

/// Title row of a navigator view: semibold title, faint subtitle, action icons on the right.
/// `salt` distinguishes element ids; action 0.. correspond to the caller's list.
fn title_row_el(th: &Theme, title: &str, sub: &str, actions: &[(char, &str)], app: &Entity<AppView>, salt: u32) -> AnyElement {
    let mut row = div()
        .h(px(28.))
        .w_full()
        .flex()
        .items_center()
        .flex_none()
        .pl(px(12.))
        .child(div().text_size(px(12.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.text).truncate().min_w_0().child(title.to_string()));
    if !sub.is_empty() {
        row = row.child(div().ml(px(8.)).text_size(px(11.5)).text_color(th.faint).truncate().min_w_0().child(sub.to_string()));
    }
    row = row.child(div().flex_1());
    for (i, (icon, tip)) in actions.iter().enumerate() {
        let t = app.clone();
        let tip = tip.to_string();
        let th2 = th.clone();
        row = row.child(
            icons::icon_button(format!("review-title-{salt}-{i}"), *icon, &tip, th, 22.0, 15.0, false).on_click(move |_, _, cx| {
                let _ = t.update(cx, |a, cx| a.review_title_action(salt, i, cx));
                let _ = th2;
            }),
        );
    }
    row.into_any_element()
}

// ── diff view element ───────────────────────────────────────────────────────────

pub struct DiffSnapshot {
    pub fd: Option<Arc<FileDiff>>,
    pub th: Theme,
    pub font_size: f32,
    pub scroll_x: f32,
    pub active: Option<(usize, usize)>,
    pub fg: Col,
    pub minimap: bool,
}

/// How a diff row shows in the minimap: added and deleted rows get a band
/// across its full width.
pub fn diff_minimap_band(kind: Kind, th: &Theme) -> Option<MmBand> {
    match kind {
        Kind::Ctx => None,
        Kind::Add => Some(MmBand::Row(mul_alpha(th.git_added, 0.45))),
        Kind::Del => Some(MmBand::Row(mul_alpha(th.git_deleted, 0.45))),
    }
}

struct DiffElement {
    snap: DiffSnapshot,
    app: Entity<AppView>,
}

struct DiffPrepaint {
    quads: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    /// Code is clipped to this, so long lines stay off the minimap.
    clip: Bounds<Pixels>,
    minimap: Vec<PaintQuad>,
}

impl Element for DiffElement {
    type RequestLayoutState = ();
    type PrepaintState = DiffPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        style.flex_grow = 1.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let th = &self.snap.th;
        let font_size = self.snap.font_size;
        let m = metrics(window, font_size);
        let mono = crate::icons::mono_font();
        let mut quads: Vec<PaintQuad> = vec![fill(bounds, th.bg)];
        let mut draw_lines: Vec<(Point<Pixels>, ShapedLine)> = vec![];

        let Some(fd) = self.snap.fd.clone() else {
            self.app.update(cx, |a, _| {
                a.review.last_bounds = Some(bounds);
                a.review.last_line_h = m.line_h;
                a.review.last_char_w = m.char_w;
            });
            return DiffPrepaint { quads, lines: draw_lines, clip: bounds, minimap: vec![] };
        };
        if let Some(msg) = &fd.message {
            let run = TextRun { len: msg.len(), font: font(crate::icons::UI_FAMILY), color: th.dim, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(msg.clone()), px(13.0), &[run], None);
            draw_lines.push((point(bounds.left() + px(20.0), bounds.top() + px(20.0)), shaped));
            self.app.update(cx, |a, _| {
                a.review.last_bounds = Some(bounds);
                a.review.last_line_h = m.line_h;
                a.review.last_char_w = m.char_w;
            });
            return DiffPrepaint { quads, lines: draw_lines, clip: bounds, minimap: vec![] };
        }

        // pending hunk scroll (needs line_h)
        self.app.update(cx, |a, _| {
            a.review.apply_pending_hunk(m.line_h);
        });
        let scroll_y = {
            let a = self.app.read(cx);
            a.review.scroll_y
        };
        let scroll_x = self.snap.scroll_x;
        let max_y = (fd.lines.len() as f32 - 3.0).max(0.0) * m.line_h;
        let view_h = f32::from(bounds.bottom() - bounds.top());
        let scroll_y = scroll_y.clamp(0.0, max_y);
        let numw = fd.numw;
        let gutter_w = (2 * numw + 4) as f32 * m.char_w;
        let first = (scroll_y / m.line_h) as usize;
        let rows = (f32::from(bounds.bottom() - bounds.top()) / m.line_h) as usize + 2;
        let y0 = f32::from(bounds.top()) - (scroll_y - first as f32 * m.line_h);
        let code_x = f32::from(bounds.left()) + gutter_w + 6.0 - scroll_x;
        let show_minimap = self.snap.minimap && f32::from(bounds.right() - bounds.left()) > 520.0;
        let mm_rect = show_minimap.then(|| Bounds::from_corners(point(bounds.right() - px(MM_W), bounds.top()), bounds.bottom_right()));
        let body_right = mm_rect.map(|r| r.left()).unwrap_or(bounds.right());
        let body_w = body_right - bounds.left();
        let code_clip_right = f32::from(body_right);
        let code_clip_left = f32::from(bounds.left()) + gutter_w;

        self.app.update(cx, |a, _| {
            a.review.last_first = first;
            a.review.last_bounds = Some(bounds);
            a.review.last_line_h = m.line_h;
            a.review.last_char_w = m.char_w;
            a.review.last_gutter_w = gutter_w;
            a.review.scroll_y = scroll_y;
            a.review.last_minimap = mm_rect;
        });

        let fg = self.snap.fg;
        for r in 0..rows {
            let i = first + r;
            let Some(l) = fd.lines.get(i) else { break };
            let y = y0 + r as f32 * m.line_h;
            let row_rect = Bounds::new(point(bounds.left(), px(y)), size(body_w, px(m.line_h)));
            let (bg, word_c, gut) = match l.kind {
                Kind::Ctx => (None, None, None),
                Kind::Add => (Some(th.add_bg), Some(th.add_word), Some(th.add_gut)),
                Kind::Del => (Some(th.del_bg), Some(th.del_word), Some(th.del_gut)),
            };
            if let Some(c) = bg {
                quads.push(fill(row_rect, c));
            }
            if let Some(c) = gut {
                quads.push(fill(Bounds::new(row_rect.origin, size(px(gutter_w), px(m.line_h))), c));
            }
            let num = |n: u32| if n > 0 { n.to_string() } else { String::new() };
            let nc = match l.kind {
                Kind::Ctx => th.lnum,
                Kind::Add => th.green,
                Kind::Del => th.red,
            };
            for (txt, xoff_chars) in [(num(l.old), numw as f32), (num(l.new), (2 * numw + 1) as f32)] {
                if txt.is_empty() {
                    continue;
                }
                let run = TextRun { len: txt.len(), font: mono.clone(), color: nc, background_color: None, underline: None, strikethrough: None };
                let shaped = window.text_system().shape_line(SharedString::from(txt), px(font_size), &[run], None);
                let x = f32::from(bounds.left()) + xoff_chars * m.char_w - f32::from(shaped.width);
                draw_lines.push((point(px(x), px(y)), shaped));
            }
            let mark = match l.kind {
                Kind::Ctx => "",
                Kind::Add => "+",
                Kind::Del => "−",
            };
            if !mark.is_empty() {
                let run = TextRun { len: mark.len(), font: mono.clone(), color: nc, background_color: None, underline: None, strikethrough: None };
                let shaped = window.text_system().shape_line(SharedString::from(mark), px(font_size), &[run], None);
                let x = f32::from(bounds.left()) + (2 * numw + 2) as f32 * m.char_w;
                draw_lines.push((point(px(x), px(y)), shaped));
            }
            if self.snap.active.is_some_and(|(s, en)| i >= s && i <= en) {
                quads.push(fill(Bounds::new(point(px(f32::from(bounds.left()) + gutter_w - 3.0), px(y)), size(px(3.0), px(m.line_h))), th.accent));
            }
            // code with syntax colours
            let text = &l.text;
            let mut runs: Vec<TextRun> = Vec::new();
            let mut used = 0usize;
            if let Some(Some(st)) = fd.styles.get(i) {
                for &(len, tok) in st.iter() {
                    let end = (used + len as usize).min(text.len());
                    if end > used && text.is_char_boundary(used) && text.is_char_boundary(end) {
                        let mut f = mono.clone();
                        if tok.bold {
                            f = f.bold();
                        }
                        if tok.italic {
                            f = f.italic();
                        }
                        runs.push(TextRun { len: end - used, font: f, color: tok.color, background_color: None, underline: None, strikethrough: None });
                    }
                    used = end;
                }
            }
            if used < text.len() {
                runs.push(TextRun { len: text.len() - used, font: mono.clone(), color: fg, background_color: None, underline: None, strikethrough: None });
            }
            if runs.is_empty() {
                runs.push(TextRun { len: 0, font: mono.clone(), color: fg, background_color: None, underline: None, strikethrough: None });
            }
            let shaped = window.text_system().shape_line(SharedString::from(text.clone()), px(font_size), &runs, None);
            if let (Some(ws), Some(wc)) = (fd.words.get(&i), word_c) {
                for &(a, b) in ws {
                    let xa = f32::from(shaped.x_for_index(a.min(text.len())));
                    let xb = f32::from(shaped.x_for_index(b.min(text.len())));
                    let rect = Bounds::from_corners(
                        point(px((code_x + xa).max(code_clip_left)), px(y + 1.0)),
                        point(px((code_x + xb).min(code_clip_right)), px(y + m.line_h - 1.0)),
                    );
                    if rect.size.width > px(0.0) {
                        quads.push(quad(rect, px(2.0), wc, px(0.0), gpui::transparent_black(), Default::default()));
                    }
                }
            }
            draw_lines.push((point(px(code_x), px(y)), shaped));
        }

        let mut minimap = vec![];
        if let Some(r) = mm_rect {
            let n = fd.lines.len().max(1);
            let cap = (f32::from(r.bottom() - r.top()) / MM_LINE_H).floor().max(1.0) as usize;
            let mm_first = minimap_first(n, cap, scroll_y, max_y);
            let mm_last = (mm_first + cap).min(fd.lines.len());
            minimap.push(fill(r, th.bg));
            for (k, i) in (mm_first..mm_last).enumerate() {
                if let Some(band) = diff_minimap_band(fd.lines[i].kind, th) {
                    minimap.push(minimap_band_quad(band, r, f32::from(r.top()) + k as f32 * MM_LINE_H));
                }
            }
            for (k, i) in (mm_first..mm_last).enumerate() {
                let toks = fd.styles.get(i).and_then(|t| t.as_ref());
                minimap_text(&mut minimap, r, f32::from(r.top()) + k as f32 * MM_LINE_H, &fd.lines[i].text, toks, fg);
            }
            let view_lines = (view_h / m.line_h).floor().max(1.0) as usize;
            minimap.push(minimap_slider(r, first, mm_first, view_lines, th));
        }
        let clip = Bounds::from_corners(bounds.origin, point(body_right, bounds.bottom()));
        DiffPrepaint { quads, lines: draw_lines, clip, minimap }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let _ = bounds;
        for q in &prepaint.quads {
            window.paint_quad(q.clone());
        }
        let line_h = px((self.snap.font_size * 1.5).round());
        window.with_content_mask(Some(ContentMask { bounds: prepaint.clip }), |window| {
            for (origin, line) in &prepaint.lines {
                let _ = line.paint(*origin, line_h, gpui::TextAlign::Left, None, window, cx);
            }
        });
        for q in &prepaint.minimap {
            window.paint_quad(q.clone());
        }
    }
}

pub fn diff_element(snap: DiffSnapshot, app: Entity<AppView>) -> AnyElement {
    let el = DiffElement { snap, app };
    // wrap in a div so the element gets the flex space; element itself is w/h 100%
    div().size_full().flex().flex_col().child(el).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_minimap_marks_added_and_deleted_rows_across_its_width() {
        let th = Theme::warm_dark();
        assert_eq!(diff_minimap_band(Kind::Ctx, &th), None);
        let (add, del) = (diff_minimap_band(Kind::Add, &th).unwrap(), diff_minimap_band(Kind::Del, &th).unwrap());
        assert!(matches!(add, MmBand::Row(_)) && matches!(del, MmBand::Row(_)));
        assert_ne!(add, del);
        let r = Bounds::new(point(px(10.), px(0.)), size(px(72.), px(500.)));
        let q = minimap_band_quad(add, r, 8.0);
        assert_eq!(q.bounds.size.width, r.size.width);
    }
}

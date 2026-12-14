//! Quick-open palette: files, workspace symbols (#), file symbols (@), go to line (:), commands (>).

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};

use gpui::{
    AnyElement, App as GpuiApp, Context, Div, Entity, IntoElement, KeyDownEvent,
    ScrollStrategy, SharedString, UniformListScrollHandle, Window, div, prelude::*, px,
    uniform_list,
};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::app::AppView;
use crate::icons;
use crate::input::TextInput;
use crate::symbols::{Index, Symbol};
use crate::theme::Theme;

thread_local! {
    static MATCHERS: RefCell<(Matcher, Matcher)> =
        RefCell::new((Matcher::new(Config::DEFAULT), Matcher::new(Config::DEFAULT.match_paths())));
}

/// Fuzzy-rank `items` against `query`; returns (index, score) best first, at most `limit`.
pub fn fuzzy<'a>(query: &str, items: impl Iterator<Item = &'a str>, paths: bool, limit: usize) -> Vec<(usize, u32)> {
    let pat = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = vec![];
    let mut out: Vec<(usize, u32, usize)> = MATCHERS.with(|m| {
        let mut m = m.borrow_mut();
        let matcher = if paths { &mut m.1 } else { &mut m.0 };
        items
            .enumerate()
            .filter_map(|(i, s)| pat.score(Utf32Str::new(s, &mut buf), matcher).map(|sc| (i, sc, s.len())))
            .collect()
    });
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    out.truncate(limit);
    out.into_iter().map(|(i, s, _)| (i, s)).collect()
}

fn match_indices(query: &str, s: &str, paths: bool) -> Vec<u32> {
    let pat = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = vec![];
    let mut idx = vec![];
    MATCHERS.with(|m| {
        let mut m = m.borrow_mut();
        let matcher = if paths { &mut m.1 } else { &mut m.0 };
        pat.indices(Utf32Str::new(s, &mut buf), matcher, &mut idx);
    });
    idx.sort_unstable();
    idx.dedup();
    idx
}

#[derive(Clone)]
pub enum Target {
    File(String),
    FileLine(String, usize),
    Sym(Symbol),
    Line(usize),
    Cmd(usize),
    /// Save the never-saved buffer at `.0` as `.1` (None: the name typed is not usable).
    SaveAs(PathBuf, Option<PathBuf>),
}

/// Where "Save as" puts `input`: a path relative to the workspace `root`.
/// Refuses empty names, directories, paths leaving the workspace, and
/// anything that already exists (so naming a buffer never overwrites a file).
pub fn save_as_target(root: &Path, input: &str, exists: impl Fn(&Path) -> bool) -> Result<PathBuf, String> {
    let name = input.trim();
    if name.is_empty() {
        return Err("Type a file name, relative to the workspace".into());
    }
    if name.ends_with('/') || name.ends_with('\\') {
        return Err(format!("{name} is a folder; add a file name"));
    }
    let rel = Path::new(name);
    if !rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err("Use a path inside the workspace".into());
    }
    let path: PathBuf = std::iter::once(root.as_os_str()).chain(rel.components().filter_map(|c| match c {
        Component::Normal(x) => Some(x),
        _ => None,
    })).collect();
    if exists(&path) {
        return Err(format!("{name} already exists"));
    }
    Ok(path)
}

#[derive(Clone)]
pub struct Item {
    label: String,
    detail: String,
    sym: Option<Symbol>,
    target: Target,
    paths: bool,
}

pub struct Palette {
    pub open: bool,
    pub input: Entity<TextInput>,
    pub selected: usize,
    pub focus_pending: bool,
    key: String,
    pub items: Vec<Item>,
    pub file_syms: Vec<Symbol>,
    pub defs: Option<(String, Vec<Symbol>)>,
    pub line_count: usize,
    /// "Save as" mode: (the buffer being named, the workspace root).
    pub save_as: Option<(PathBuf, PathBuf)>,
    pub scroll: UniformListScrollHandle,
}

impl Palette {
    pub fn new(cx: &mut Context<AppView>) -> Self {
        let input = cx.new(|cx| {
            let mut t = TextInput::new(cx);
            t.font_size = 15.5;
            t
        });
        Palette {
            open: false,
            input,
            selected: 0,
            focus_pending: false,
            key: String::new(),
            items: vec![],
            file_syms: vec![],
            defs: None,
            line_count: 0,
            save_as: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn style_input(&self, th: &Theme, cx: &mut Context<AppView>) {
        self.input.update(cx, |t, cx| {
            t.set_style(th.text, th.faint, th.selection, th.cursor, 15.5, gpui::font(crate::icons::UI_FAMILY).family);
            cx.notify();
        });
    }

    pub fn show_with(&mut self, prefix: &str, cx: &mut Context<AppView>) {
        self.save_as = None;
        self.open = true;
        self.selected = 0;
        self.focus_pending = true;
        self.key = "\u{1}".into();
        if !prefix.is_empty() {
            self.defs = None;
        }
        let prefix = prefix.to_string();
        self.input.update(cx, |t, cx| t.set_content(prefix, cx));
    }

    /// Ask for a name for the never-saved buffer `doc`.
    pub fn show_save_as(&mut self, doc: PathBuf, root: PathBuf, cx: &mut Context<AppView>) {
        self.show_with("", cx);
        self.defs = None;
        self.save_as = Some((doc, root));
    }

    pub fn show_defs(&mut self, name: String, defs: Vec<Symbol>, cx: &mut Context<AppView>) {
        self.save_as = None;
        self.defs = Some((name, defs));
        self.open = true;
        self.selected = 0;
        self.focus_pending = true;
        self.key = "\u{1}".into();
        self.input.update(cx, |t, cx| t.set_content("", cx));
    }

    pub fn close(&mut self) {
        self.open = false;
        self.defs = None;
        self.save_as = None;
    }

    fn rebuild(&mut self, src: &Sources, input: &str) {
        self.key = input.to_string();
        self.selected = 0;
        let q = input;
        self.items.clear();
        if let Some((doc, root)) = &self.save_as {
            let (label, to) = match save_as_target(root, q, |p| p.exists()) {
                Ok(to) => (format!("Save as {}", q.trim()), Some(to)),
                Err(why) => (why, None),
            };
            self.items.push(Item { label, detail: String::new(), sym: None, target: Target::SaveAs(doc.clone(), to), paths: false });
            return;
        }
        if let Some((_, defs)) = &self.defs {
            let names: Vec<String> = defs.iter().map(|s| format!("{} {}", s.name, s.path)).collect();
            let order: Vec<usize> = if q.is_empty() { (0..defs.len()).collect() } else { fuzzy(q, names.iter().map(|s| s.as_str()), true, 200).into_iter().map(|x| x.0).collect() };
            for i in order {
                let s = &defs[i];
                self.items.push(Item { label: s.name.to_string(), detail: format!("{}:{}", s.path, s.line + 1), sym: Some(s.clone()), target: Target::Sym(s.clone()), paths: false });
            }
            return;
        }
        if let Some(rest) = q.strip_prefix(':') {
            let n: usize = rest.trim().parse().unwrap_or(0);
            let label = if n > 0 { format!("Go to line {n}") } else { format!("Type a line number (1–{})", self.line_count) };
            self.items.push(Item { label, detail: String::new(), sym: None, target: Target::Line(n.saturating_sub(1)), paths: false });
        } else if let Some(rest) = q.strip_prefix('>') {
            let rest = rest.trim();
            let order: Vec<usize> = if rest.is_empty() {
                (0..src.commands.len()).collect()
            } else {
                fuzzy(rest, src.commands.iter().map(|c| c.0), false, 100).into_iter().map(|x| x.0).collect()
            };
            for i in order {
                let (name, keys) = src.commands[i];
                self.items.push(Item { label: name.into(), detail: keys.into(), sym: None, target: Target::Cmd(i), paths: false });
            }
        } else if let Some(rest) = q.strip_prefix('@') {
            let rest = rest.trim();
            let syms = &self.file_syms;
            let order: Vec<usize> = if rest.is_empty() {
                (0..syms.len()).filter(|&i| syms[i].kind != crate::symbols::Kind::Variable || syms[i].indent == 0).collect()
            } else {
                fuzzy(rest, syms.iter().map(|s| &*s.name), false, 300).into_iter().map(|x| x.0).collect()
            };
            for i in order {
                let s = &syms[i];
                self.items.push(Item { label: s.name.to_string(), detail: format!(":{}", s.line + 1), sym: Some(s.clone()), target: Target::Sym(s.clone()), paths: false });
            }
        } else if q.starts_with('#') {
            let rest = q.trim_start_matches('#').trim();
            if rest.is_empty() {
                return;
            }
            let all: Vec<&Symbol> = src.index.iter().collect();
            let pat = Pattern::parse(rest, CaseMatching::Smart, Normalization::Smart);
            let mut buf = vec![];
            let mut scored: Vec<(u32, &Symbol)> = MATCHERS.with(|m| {
                let mut m = m.borrow_mut();
                all.iter()
                    .filter_map(|s| pat.score(Utf32Str::new(&s.name, &mut buf), &mut m.0).map(|sc| (sc + s.kind.weight() * 2 + u32::from(&*s.name == rest) * 40, *s)))
                    .collect()
            });
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.len().cmp(&b.1.name.len())).then(a.1.path.cmp(&b.1.path)));
            for (_, s) in scored.into_iter().take(300) {
                self.items.push(Item { label: s.name.to_string(), detail: format!("{}:{}", s.path, s.line + 1), sym: Some(s.clone()), target: Target::Sym(s.clone()), paths: false });
            }
        } else {
            // files, optionally "name:line"
            let (fq, line) = match q.rsplit_once(':') {
                Some((a, b)) if b.trim().parse::<usize>().is_ok() => (a, b.trim().parse::<usize>().ok()),
                _ => (q, None),
            };
            let order: Vec<usize> = if fq.trim().is_empty() {
                // recent files first, then everything
                let mut v: Vec<usize> = src.recent.iter().filter_map(|r| src.files.iter().position(|f| f == r)).collect();
                let rest: Vec<usize> = (0..src.files.len().min(200)).filter(|i| !v.contains(i)).collect();
                v.extend(rest);
                v
            } else {
                fuzzy(fq.trim(), src.files.iter().map(|s| s.as_str()), true, 200).into_iter().map(|x| x.0).collect()
            };
            for i in order {
                let f = &src.files[i];
                let (dir, name) = f.rsplit_once('/').unwrap_or(("", f));
                let target = match line {
                    Some(l) => Target::FileLine(f.clone(), l.saturating_sub(1)),
                    None => Target::File(f.clone()),
                };
                self.items.push(Item { label: name.into(), detail: dir.into(), sym: None, target, paths: true });
            }
        }
    }

    pub fn move_selection(&mut self, down: bool) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        self.selected = if down { (self.selected + 1) % n } else { (self.selected + n - 1) % n };
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }

    pub fn chosen(&self) -> Option<Target> {
        self.items.get(self.selected).map(|it| it.target.clone())
    }

    /// The overlay element; returns the chosen target via the app entity when picked.
    pub fn element(&mut self, th: &Theme, src: &Sources, top: f32, app: &Entity<AppView>, window: &mut Window, cx: &mut GpuiApp) -> AnyElement {
        if !self.open {
            return div().into_any_element();
        }
        let input_text = self.input.read(cx).content.to_string();
        if self.key != input_text {
            self.rebuild(src, &input_text);
        }
        let th = th.clone();
        let w = (f32::from(window.bounds().size.width) * 0.5).clamp(460.0, 680.0);
        let hint = match (&self.defs, &self.save_as) {
            (_, Some(_)) => "Save as… (path relative to the workspace)".to_string(),
            (Some((name, d)), _) => format!("{} definitions of ‘{name}’", d.len()),
            (None, None) => "Search files by name (# symbols, @ in file, : line, > commands)".into(),
        };
        self.input.update(cx, |t, _| t.placeholder = hint.clone().into());

        let glyph = match input_text.chars().next() {
            _ if self.save_as.is_some() => icons::GO_TO_FILE,
            Some('#') | Some('@') => icons::SYMBOL_CLASS,
            Some('>') => icons::ARROW_RIGHT,
            Some(':') => icons::GO_TO_FILE,
            _ => icons::SEARCH,
        };
        let items = self.items.clone();
        let items_len = items.len();
        let selected = self.selected;
        let q = input_text.trim_start_matches(['#', '@', '>', ':']).trim().to_string();
        let q = q.rsplit_once(':').filter(|(_, b)| b.parse::<usize>().is_ok()).map(|(a, _)| a.to_string()).unwrap_or(q);
        let indexing = input_text.starts_with('#') && !src.index_ready;
        let empty_msg = if input_text.trim() == "#" { "Type to search symbols across the workspace" } else { "No matching results" };

        let app_t = app.clone();
        let row_h = 28.0;
        let list_h = row_h * items.len().min(13) as f32;
        let scroll = self.scroll.clone();
        let app_r = app.clone();
        let list = uniform_list("palette-list", items.len(), move |range, _w, _cx| {
            let mut out = vec![];
            for i in range {
                let it = &items[i];
                let mut row = div()
                    .id(("palette-row", i))
                    .h(px(28.))
                    .w_full()
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer();
                if i == selected {
                    row = row.bg(th.list_sel);
                } else {
                    let hover = th.hover;
                    row = row.hover(move |this| this.bg(hover));
                }
                if let Some(s) = &it.sym {
                    let (g, c) = icons::symbol_icon(s.kind);
                    row = row.child(div().w(px(22.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(g, 15.0, c)));
                } else if it.paths {
                    let (g, c) = icons::file_icon(&it.label);
                    row = row.child(div().w(px(22.)).flex_none().flex().items_center().justify_center().child(icons::icon_el(g, 15.0, c)));
                }
                // label with matched characters highlighted
                let idx = if q.is_empty() { vec![] } else { match_indices(&q, &it.label, it.paths) };
                let mut label_div = div().flex().items_center().flex_none();
                let mut seg = String::new();
                let mut seg_hit = false;
                let flush = |label_div: Div, seg: &mut String, hit: bool| -> Div {
                    if seg.is_empty() {
                        return label_div;
                    }
                    let s = std::mem::take(seg);
                    if hit {
                        label_div.child(div().flex_none().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.link).child(s))
                    } else {
                        label_div.child(div().flex_none().text_size(px(13.)).text_color(th.text).child(s))
                    }
                };
                for (ci, ch) in it.label.chars().enumerate() {
                    let hit = idx.binary_search(&(ci as u32)).is_ok();
                    if !seg.is_empty() && hit != seg_hit {
                        label_div = flush(label_div, &mut seg, seg_hit);
                    }
                    seg_hit = hit;
                    seg.push(ch);
                }
                label_div = flush(label_div, &mut seg, seg_hit);
                row = row.child(label_div);
                if matches!(it.target, Target::Cmd(_)) {
                    if !it.detail.is_empty() {
                        row = row.child(
                            div()
                                .ml_auto()
                                .flex_none()
                                .px(px(6.))
                                .h(px(18.))
                                .flex()
                                .items_center()
                                .rounded(px(3.))
                                .border_1()
                                .border_color(th.border)
                                .bg(th.side)
                                .text_size(px(11.5))
                                .text_color(th.dim)
                                .child(it.detail.clone()),
                        );
                    }
                } else if !it.detail.is_empty() {
                    row = row.child(div().ml(px(10.)).flex_none().text_size(px(12.)).text_color(th.faint).child(SharedString::from(it.detail.clone())));
                }
                let t = app_r.clone();
                row = row.on_click(move |_, _, cx| {
                    let _ = t.update(cx, |a, cx| a.palette_choose_at(i, cx));
                });
                out.push(row);
            }
            out
        })
        .track_scroll(&scroll)
        .w_full()
        .h(px(list_h.max(0.0)));

        let _app_c = app.clone();
        let mut card = div()
            .w(px(w))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(th.bg)
            .border_1()
            .border_color(th.border_strong)
            .shadow_lg()
            .p(px(6.))
            .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
            })
            .on_key_down({
                let t = app_t.clone();
                move |ev: &KeyDownEvent, _window, cx| {
                    let handled = match ev.keystroke.key.as_str() {
                        "down" => {
                            let _ = t.update(cx, |a, cx| {
                                a.palette.move_selection(true);
                                cx.notify();
                            });
                            true
                        }
                        "up" => {
                            let _ = t.update(cx, |a, cx| {
                                a.palette.move_selection(false);
                                cx.notify();
                            });
                            true
                        }
                        "enter" => {
                            let _ = t.update(cx, |a, cx| a.palette_choose_selected(cx));
                            true
                        }
                        "escape" => {
                            let _ = t.update(cx, |a, cx| {
                                a.palette.close();
                                cx.notify();
                            });
                            true
                        }
                        _ => false,
                    };
                    if handled {
                        cx.stop_propagation();
                    }
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(40.))
                    .child(div().pl(px(10.)).child(icons::icon_el(glyph, 17.0, th.accent)))
                    .child(div().flex_1().h_full().child(self.input.clone())),
            )
            .child(div().h(px(1.)).mx(px(-6.)).mt(px(6.)).bg(th.border));
        if indexing {
            card = card.child(div().px(px(8.)).py(px(4.)).text_size(px(12.)).text_color(th.faint).child("Indexing symbols…"));
        }
        if items_len == 0 {
            card = card.child(div().px(px(8.)).py(px(6.)).text_size(px(12.5)).text_color(th.faint).child(empty_msg.to_string()));
        } else {
            card = card.child(list);
        }

        let app_o = app.clone();
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(top))
            .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                let _ = app_o.update(cx, |a, cx| {
                    a.palette.close();
                    cx.notify();
                });
            })
            .child(card)
            .into_any_element()
    }
}

pub struct Sources<'a> {
    pub files: &'a [String],
    pub index: &'a Index,
    pub index_ready: bool,
    pub commands: &'a [(&'static str, &'static str)],
    pub recent: &'a [String],
}

pub type Recent = Vec<String>;

pub fn push_recent(r: &mut Recent, rel: &str) {
    r.retain(|x| x != rel);
    r.insert(0, rel.to_string());
    r.truncate(30);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_names_a_new_file_inside_the_workspace() {
        let root = Path::new("/ws");
        let none = |_: &Path| false;
        assert_eq!(save_as_target(root, " notes/a.py ", none), Ok(PathBuf::from("/ws/notes/a.py")));
        assert_eq!(save_as_target(root, "./a.rs", none), Ok(PathBuf::from("/ws/a.rs")));
        for bad in ["", "   ", "notes/", "../a.py", "/etc/passwd", "a/../../b"] {
            assert!(save_as_target(root, bad, none).is_err(), "{bad:?} accepted");
        }
        let taken = |p: &Path| p == Path::new("/ws/README.md");
        assert!(save_as_target(root, "README.md", taken).unwrap_err().contains("already exists"));
    }
}

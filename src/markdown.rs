//! Markdown view mode: the document parsed into a flat run of blocks, one
//! row each in a virtualized list. Lists and quotes don't nest as elements;
//! each block carries its quote depth, list depth and (on an item's first
//! block) its bullet, and the view indents by those.

use std::ops::Range;
use std::path::{Path, PathBuf};

/// Inline style of a run of text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}

/// A paragraph's (or heading's, or table cell's) text with its styled runs.
/// `spans` cover `text` end to end, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
    /// Byte ranges of `text` that are links, with their destination.
    pub links: Vec<(Range<usize>, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageRef {
    pub src: String,
    pub alt: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Heading(u8, Inline),
    Para(Inline),
    Code { lang: String, text: String },
    Table { align: Vec<Align>, head: Vec<Inline>, rows: Vec<Vec<Inline>> },
    Rule,
    Html(String),
    /// A paragraph of nothing but local images.
    Images(Vec<ImageRef>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bullet {
    Dot,
    Num(u64),
    Task(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: Kind,
    /// Source line (0-based) the block starts on.
    pub line: usize,
    pub quote: u8,
    /// List nesting depth (0 outside lists).
    pub depth: u8,
    /// Set on the first block of a list item.
    pub bullet: Option<Bullet>,
}

/// Where a link goes, seen from the markdown file at `from`.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(String),
    /// A file (and maybe a heading anchor in it).
    File(PathBuf, Option<String>),
    /// A heading in this file.
    Anchor(String),
}

pub fn is_markdown(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("md" | "markdown" | "mdx" | "mkd" | "mdown"))
}

pub fn parse(src: &str) -> Vec<Block> {
    use pulldown_cmark::{Options, Parser};
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut b = Builder::new(src);
    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        b.event(ev, range.start);
    }
    b.close_implicit();
    b.out
}

enum CurKind {
    Para { implicit: bool },
    Heading(u8),
    Cell,
}

struct Cur {
    kind: CurKind,
    inl: Inline,
    line: usize,
    images: Vec<ImageRef>,
    /// Anything but local images and white space.
    other: bool,
}

struct TableB {
    align: Vec<Align>,
    head: Vec<Inline>,
    rows: Vec<Vec<Inline>>,
    row: Vec<Inline>,
    line: usize,
}

struct Builder {
    line_starts: Vec<usize>,
    out: Vec<Block>,
    quote: u8,
    /// One entry per open list: the next item's number for ordered lists.
    lists: Vec<Option<u64>>,
    bullet: Option<Bullet>,
    cur: Option<Cur>,
    bold: u32,
    italic: u32,
    strike: u32,
    links: Vec<(usize, String)>,
    /// Inside an image: its source and the alt text so far.
    image: Option<(String, String)>,
    code: Option<(String, String, usize)>,
    html: Option<(String, usize)>,
    table: Option<TableB>,
}

fn is_remote(src: &str) -> bool {
    src.contains("://") || src.starts_with("//") || src.starts_with("data:")
}

impl Builder {
    fn new(src: &str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(memchr::memchr_iter(b'\n', src.as_bytes()).map(|i| i + 1));
        Builder {
            line_starts,
            out: vec![],
            quote: 0,
            lists: vec![],
            bullet: None,
            cur: None,
            bold: 0,
            italic: 0,
            strike: 0,
            links: vec![],
            image: None,
            code: None,
            html: None,
            table: None,
        }
    }

    fn line(&self, off: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= off).saturating_sub(1)
    }

    fn emit(&mut self, kind: Kind, line: usize) {
        let depth = self.lists.len().min(u8::MAX as usize) as u8;
        self.out.push(Block { kind, line, quote: self.quote, depth, bullet: self.bullet.take() });
    }

    fn open(&mut self, kind: CurKind, line: usize) {
        self.cur = Some(Cur { kind, inl: Inline::default(), line, images: vec![], other: false });
    }

    /// Text of a tight list item comes without a paragraph around it.
    fn ensure_open(&mut self, off: usize) {
        if self.cur.is_none() {
            let line = self.line(off);
            self.open(CurKind::Para { implicit: true }, line);
        }
    }

    fn close_implicit(&mut self) {
        if matches!(self.cur, Some(Cur { kind: CurKind::Para { implicit: true }, .. })) {
            self.close();
        }
    }

    fn close(&mut self) {
        let Some(c) = self.cur.take() else { return };
        let kind = match c.kind {
            CurKind::Heading(l) => Kind::Heading(l, c.inl),
            CurKind::Para { .. } if !c.other && !c.images.is_empty() => Kind::Images(c.images),
            CurKind::Para { .. } => Kind::Para(c.inl),
            CurKind::Cell => {
                if let Some(t) = &mut self.table {
                    t.row.push(c.inl);
                }
                return;
            }
        };
        self.emit(kind, c.line);
    }

    fn style(&self) -> Style {
        Style { bold: self.bold > 0, italic: self.italic > 0, code: false, strike: self.strike > 0, link: !self.links.is_empty() }
    }

    fn push(&mut self, s: &str, code: bool, off: usize) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(s);
            return;
        }
        self.ensure_open(off);
        let style = Style { code, ..self.style() };
        let c = self.cur.as_mut().unwrap();
        if !s.trim().is_empty() {
            c.other = true;
        }
        push_run(&mut c.inl, s, style);
    }

    fn event(&mut self, ev: pulldown_cmark::Event, off: usize) {
        use pulldown_cmark::{CodeBlockKind, Event as E, Tag, TagEnd};
        if let Some((_, text, _)) = &mut self.code {
            match ev {
                E::Text(t) => text.push_str(&t),
                E::End(TagEnd::CodeBlock) => {
                    let (lang, mut text, line) = self.code.take().unwrap();
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    self.emit(Kind::Code { lang, text }, line);
                }
                _ => {}
            }
            return;
        }
        if let Some((text, _)) = &mut self.html {
            match ev {
                E::Html(t) | E::Text(t) => text.push_str(&t),
                E::End(TagEnd::HtmlBlock) => {
                    let (text, line) = self.html.take().unwrap();
                    let t = text.trim_end();
                    if !t.is_empty() && !(t.starts_with("<!--") && t.ends_with("-->")) {
                        self.emit(Kind::Html(t.to_string()), line);
                    }
                }
                _ => {}
            }
            return;
        }
        match ev {
            E::Start(tag) => match tag {
                Tag::Paragraph => {
                    self.close_implicit();
                    let line = self.line(off);
                    self.open(CurKind::Para { implicit: false }, line);
                }
                Tag::Heading { level, .. } => {
                    self.close_implicit();
                    let line = self.line(off);
                    self.open(CurKind::Heading(level as u8), line);
                }
                Tag::BlockQuote(_) => {
                    self.close_implicit();
                    self.quote = self.quote.saturating_add(1);
                }
                Tag::CodeBlock(kind) => {
                    self.close_implicit();
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info.split(|c: char| c.is_whitespace() || c == ',' || c == '{').next().unwrap_or("").to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    self.code = Some((lang, String::new(), self.line(off)));
                }
                Tag::HtmlBlock => {
                    self.close_implicit();
                    self.html = Some((String::new(), self.line(off)));
                }
                Tag::List(start) => {
                    self.close_implicit();
                    self.lists.push(start);
                }
                Tag::Item => {
                    self.close_implicit();
                    self.bullet = Some(match self.lists.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            Bullet::Num(*n - 1)
                        }
                        _ => Bullet::Dot,
                    });
                }
                Tag::Table(al) => {
                    self.close_implicit();
                    let align = al
                        .iter()
                        .map(|a| match a {
                            pulldown_cmark::Alignment::Center => Align::Center,
                            pulldown_cmark::Alignment::Right => Align::Right,
                            _ => Align::Left,
                        })
                        .collect();
                    self.table = Some(TableB { align, head: vec![], rows: vec![], row: vec![], line: self.line(off) });
                }
                Tag::TableHead | Tag::TableRow => {
                    if let Some(t) = &mut self.table {
                        t.row.clear();
                    }
                }
                Tag::TableCell => self.open(CurKind::Cell, self.line(off)),
                Tag::Emphasis => self.italic += 1,
                Tag::Strong => self.bold += 1,
                Tag::Strikethrough => self.strike += 1,
                Tag::Link { dest_url, .. } => {
                    self.ensure_open(off);
                    let at = self.cur.as_ref().map(|c| c.inl.text.len()).unwrap_or(0);
                    self.links.push((at, dest_url.to_string()));
                }
                Tag::Image { dest_url, .. } => {
                    self.ensure_open(off);
                    self.image = Some((dest_url.to_string(), String::new()));
                }
                _ => {}
            },
            E::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::TableCell => self.close(),
                TagEnd::BlockQuote(_) => {
                    self.close_implicit();
                    self.quote = self.quote.saturating_sub(1);
                }
                TagEnd::List(_) => {
                    self.close_implicit();
                    self.lists.pop();
                }
                TagEnd::Item => {
                    self.close_implicit();
                    if self.bullet.is_some() {
                        let line = self.line(off);
                        self.emit(Kind::Para(Inline::default()), line);
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = &mut self.table {
                        t.head = std::mem::take(&mut t.row);
                    }
                }
                TagEnd::TableRow => {
                    if let Some(t) = &mut self.table {
                        let row = std::mem::take(&mut t.row);
                        t.rows.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some(t) = self.table.take() {
                        self.emit(Kind::Table { align: t.align, head: t.head, rows: t.rows }, t.line);
                    }
                }
                TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
                TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
                TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
                TagEnd::Link => {
                    if let Some((at, dest)) = self.links.pop()
                        && let Some(c) = &mut self.cur
                        && c.inl.text.len() > at
                    {
                        c.inl.links.push((at..c.inl.text.len(), dest));
                    }
                }
                TagEnd::Image => {
                    if let Some((src, alt)) = self.image.take() {
                        let style = self.style();
                        let c = self.cur.as_mut().unwrap();
                        if is_remote(&src) || style.link {
                            c.other = true;
                        } else {
                            c.images.push(ImageRef { src, alt: alt.clone() });
                        }
                        push_run(&mut c.inl, &alt, style);
                    }
                }
                _ => {}
            },
            E::Text(t) => self.push(&t, false, off),
            E::Code(t) | E::InlineMath(t) | E::DisplayMath(t) => self.push(&t, true, off),
            E::SoftBreak => self.push(" ", false, off),
            E::HardBreak => self.push("\n", false, off),
            E::InlineHtml(h) => {
                let tag = h.trim().to_ascii_lowercase();
                if matches!(tag.as_str(), "<br>" | "<br/>" | "<br />") {
                    self.push("\n", false, off);
                }
            }
            E::Html(h) => self.push(&h, false, off),
            E::FootnoteReference(r) => self.push(&format!("[{r}]"), false, off),
            E::Rule => {
                self.close_implicit();
                let line = self.line(off);
                self.emit(Kind::Rule, line);
            }
            E::TaskListMarker(done) => {
                if self.bullet.is_some() {
                    self.bullet = Some(Bullet::Task(done));
                }
            }
        }
    }
}

fn push_run(inl: &mut Inline, s: &str, style: Style) {
    if s.is_empty() {
        return;
    }
    let a = inl.text.len();
    inl.text.push_str(s);
    let b = inl.text.len();
    match inl.spans.last_mut() {
        Some((r, st)) if *st == style && r.end == a => r.end = b,
        _ => inl.spans.push((a..b, style)),
    }
}

/// GitHub's heading anchor: lower case, punctuation dropped, spaces to dashes.
pub fn slug(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.trim().to_lowercase().chars() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if c == ' ' {
            out.push('-');
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn has_scheme(dest: &str) -> bool {
    match dest.split_once(':') {
        Some((scheme, _)) => scheme.len() > 1 && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')),
        None => false,
    }
}

pub fn link_target(dest: &str, from: &Path) -> Target {
    let dest = dest.trim();
    if let Some(anchor) = dest.strip_prefix('#') {
        return Target::Anchor(slug(&percent_decode(anchor)));
    }
    if has_scheme(dest) || dest.starts_with("//") {
        return Target::Url(dest.to_string());
    }
    let (path, anchor) = match dest.split_once('#') {
        Some((p, a)) => (p, Some(slug(&percent_decode(a)))),
        None => (dest, None),
    };
    let path = path.split('?').next().unwrap_or("");
    let path = Path::new(&percent_decode(path)).to_path_buf();
    let joined = if path.is_absolute() { path } else { from.parent().unwrap_or(Path::new("")).join(path) };
    let mut norm = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::ParentDir => {
                norm.pop();
            }
            std::path::Component::CurDir => {}
            c => norm.push(c),
        }
    }
    Target::File(norm, anchor)
}

/// The block showing source line `line`: the last one starting at or before it.
pub fn block_at_line(blocks: &[Block], line: usize) -> usize {
    blocks.partition_point(|b| b.line <= line).saturating_sub(1)
}


fn hash(v: &impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(v)
}

// ── view ──────────────────────────────────────────────────────────────────

use crate::syntax::{LineToks, Syntax};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{
    div, img, list, point, px, relative, AnyElement, App, FocusHandle, FontStyle, FontWeight, HighlightStyle, InteractiveText, ListAlignment,
    ListOffset, ListState, MouseButton, ObjectFit, SharedString, StrikethroughStyle, StyledText, UnderlineStyle, Window,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// A ```mermaid fence drawn as SVG, on the code block colour `bg`, in the
/// renderer's dark or light theme. Errors carry the renderer's message.
pub fn render_mermaid(src: &str, dark: bool, bg: &str) -> Result<String, String> {
    let mut opts = mermaid_rs_renderer::RenderOptions::default();
    opts.theme = if dark { mermaid_rs_renderer::Theme::dark() } else { mermaid_rs_renderer::Theme::modern() };
    opts.theme.background = bg.to_string();
    // The renderer's own pie colours are near-black in its dark theme and
    // grey in its light one; these mid-tone hues read on either.
    opts.theme.pie_colors = ["#4e79a7", "#f28e2b", "#59a14f", "#e15759", "#76b7b2", "#edc948", "#b07aa1", "#ff9da7", "#9c755f", "#bab0ac", "#86bcb6", "#d37295"].map(String::from);
    opts.theme.pie_section_text_color = "#ffffff".into();
    // A third-party layout engine: a panic on odd input must not take the editor down.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mermaid_rs_renderer::render_with_options(src, opts))) {
        Ok(Ok(svg)) => Ok(svg),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the diagram renderer failed on this input".into()),
    }
}

pub type Diagram = Result<Arc<gpui::Image>, String>;

fn is_mermaid(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("mermaid")
}

/// A markdown tab's view mode: on or off, and its parse of the text.
pub struct Preview {
    pub on: bool,
    /// (doc version, syntax set loaded, syntax, diagram look) the view was made from.
    made: Option<(u64, bool, usize, u64)>,
    /// Mermaid diagrams by block index, and rendered diagrams by (source, look),
    /// so an edit elsewhere doesn't redraw them.
    diagrams: Rc<HashMap<usize, Diagram>>,
    drawn: HashMap<u64, Diagram>,
    pub blocks: Rc<Vec<Block>>,
    /// Highlighted lines of each code block, by block index.
    code: Rc<HashMap<usize, Vec<LineToks>>>,
    pub list: ListState,
    /// The caret's line when the view opened.
    pub caret_line: Option<usize>,
}

impl Default for Preview {
    fn default() -> Self {
        Preview { on: false, made: None, diagrams: Rc::new(HashMap::new()), drawn: HashMap::new(), blocks: Rc::new(vec![]), code: Rc::new(HashMap::new()), list: ListState::new(0, ListAlignment::Top, px(600.)), caret_line: None }
    }
}

impl Preview {
    /// Re-parse if the text (or the highlighter) changed since last time.
    pub fn refresh(&mut self, version: u64, text: impl FnOnce() -> String, syntax: &Arc<Syntax>, dark: bool, bg: &str) {
        let look = hash(&(dark, bg));
        let key = (version, syntax.ready(), Arc::as_ptr(syntax) as usize, look);
        if self.made == Some(key) {
            return;
        }
        let text_changed = self.made.map(|m| m.0) != Some(version);
        if text_changed {
            let blocks = parse(&text());
            if blocks.len() != self.blocks.len() {
                let top = self.list.logical_scroll_top();
                self.list.reset(blocks.len());
                self.list.scroll_to(ListOffset { item_ix: top.item_ix.min(blocks.len()), offset_in_item: top.offset_in_item });
            } else {
                self.list.splice(0..blocks.len(), blocks.len());
            }
            self.blocks = Rc::new(blocks);
        }
        let mut diagrams = HashMap::new();
        let mut drawn = HashMap::new();
        for (i, b) in self.blocks.iter().enumerate() {
            if let Kind::Code { lang, text } = &b.kind
                && is_mermaid(lang)
            {
                let k = hash(&(text, look));
                let d = self.drawn.remove(&k).unwrap_or_else(|| {
                    render_mermaid(text, dark, bg).map(|svg| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, svg.into_bytes())))
                });
                drawn.insert(k, d.clone());
                diagrams.insert(i, d);
            }
        }
        self.drawn = drawn;
        self.diagrams = Rc::new(diagrams);
        let mut code = HashMap::new();
        if syntax.ready() {
            for (i, b) in self.blocks.iter().enumerate() {
                if let Kind::Code { lang, text } = &b.kind {
                    let lines: Vec<&str> = text.split('\n').collect();
                    if let Some(t) = syntax.highlight_code(lang, &lines) {
                        code.insert(i, t);
                    }
                }
            }
        }
        self.code = Rc::new(code);
        self.made = Some(key);
    }

    #[cfg(test)]
    pub fn diagram(&self, ix: usize) -> Option<&Diagram> {
        self.diagrams.get(&ix)
    }

    /// Index of the block at the top of the view.
    pub fn top_block(&self) -> usize {
        self.list.logical_scroll_top().item_ix.min(self.blocks.len().saturating_sub(1))
    }

    /// The source line to go back to: the caret's, if its block is still on
    /// screen (near the end the view can't bring it to the top), else the
    /// line of the block at the top.
    pub fn source_line(&self) -> usize {
        if let Some(l) = self.caret_line {
            let ix = block_at_line(&self.blocks, l);
            let view = self.list.viewport_bounds();
            if self.list.bounds_for_item(ix).is_some_and(|b| b.bottom() > view.top() && b.top() < view.bottom()) {
                return l;
            }
        }
        self.blocks.get(self.top_block()).map(|b| b.line).unwrap_or(0)
    }

    pub fn show_block(&self, ix: usize) {
        self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.) });
    }

    /// The heading whose anchor is `slug`.
    pub fn heading(&self, anchor: &str) -> Option<usize> {
        self.blocks.iter().position(|b| matches!(&b.kind, Kind::Heading(_, i) if slug(&i.text) == anchor))
    }
}

/// What the view needs from the app.
#[derive(Clone)]
pub struct Ctx {
    pub th: Theme,
    /// The editor's font size: code uses it; prose is a little larger.
    pub font_size: f32,
    pub path: PathBuf,
    pub on_link: Rc<dyn Fn(String, &mut Window, &mut App)>,
    /// Double-click: back to the source, at this line.
    pub on_source: Rc<dyn Fn(usize, &mut Window, &mut App)>,
}

const COLUMN_W: f32 = 860.;

pub fn element(pv: &Preview, ctx: Ctx, focus: &FocusHandle) -> AnyElement {
    let th = ctx.th.clone();
    let blocks = pv.blocks.clone();
    let code = pv.code.clone();
    let diagrams = pv.diagrams.clone();
    let c2 = ctx.clone();
    let body = list(pv.list.clone(), move |ix, _w, _cx| match blocks.get(ix) {
        Some(b) => {
            // A list's last item gets a paragraph's gap below it.
            let list_ends = b.depth > 0 && blocks.get(ix + 1).is_none_or(|n| n.depth == 0);
            block_el(ix, b, code.get(&ix), diagrams.get(&ix), ix == 0, list_ends, &c2)
        }
        None => div().into_any_element(),
    })
    .size_full();

    let state = pv.list.clone();
    let st_keys = pv.list.clone();
    let mut root = div()
        .id("md-preview")
        .relative()
        .flex_grow(1.)
        .flex_shrink(1.)
        .min_w_0()
        .min_h_0()
        .size_full()
        .bg(th.bg)
        .font_family(crate::icons::prose_family())
        .key_context("MarkdownPreview")
        .track_focus(focus)
        .on_mouse_down(MouseButton::Left, {
            let f = focus.clone();
            move |_, w, cx| w.focus(&f, cx)
        })
        .on_key_down(move |ev, w, cx| {
            let k = &ev.keystroke;
            if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
                return;
            }
            let page = st_keys.viewport_bounds().size.height * 0.9;
            let line = px(40.);
            match k.key.as_str() {
                "down" => st_keys.scroll_by(line),
                "up" => st_keys.scroll_by(-line),
                "pagedown" => st_keys.scroll_by(page),
                "space" if !k.modifiers.shift => st_keys.scroll_by(page),
                "space" | "pageup" => st_keys.scroll_by(-page),
                "home" => st_keys.scroll_to(ListOffset::default()),
                "end" => st_keys.scroll_to_end(),
                _ => return,
            }
            cx.stop_propagation();
            w.refresh();
        })
        .child(body);
    // Scrollbar thumb (the list has none of its own).
    let view_h = state.viewport_bounds().size.height;
    let max = state.max_offset_for_scrollbar().y;
    if max > px(1.) && view_h > px(0.) {
        let top = -state.scroll_px_offset_for_scrollbar().y;
        let total = view_h + max;
        let thumb_h = (view_h * (view_h / total)).max(px(24.));
        let y = (view_h - thumb_h) * (top / max).clamp(0., 1.);
        let drag = state.clone();
        root = root.child(
            div()
                .id("md-scrollbar")
                .absolute()
                .top_0()
                .right_0()
                .w(px(12.))
                .h_full()
                .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                    let b = drag.viewport_bounds();
                    let frac = ((ev.position.y - b.top()) / b.size.height).clamp(0., 1.);
                    drag.set_offset_from_scrollbar(point(px(0.), -(drag.max_offset_for_scrollbar().y * frac)));
                    cx.stop_propagation();
                    w.refresh();
                })
                .child(div().absolute().top(y).right(px(2.)).w(px(7.)).h(thumb_h).rounded(px(4.)).bg(th.border_strong).opacity(0.7)),
        );
    }
    root.into_any_element()
}

fn prose_size(ctx: &Ctx) -> f32 {
    (ctx.font_size + 1.5).max(13.)
}

#[allow(clippy::too_many_arguments)]
fn block_el(ix: usize, b: &Block, code: Option<&Vec<LineToks>>, diagram: Option<&Diagram>, first: bool, list_ends: bool, ctx: &Ctx) -> AnyElement {
    let th = &ctx.th;
    let size = prose_size(ctx);
    let in_list = b.depth > 0;
    let gap = match (&b.kind, in_list) {
        (_, true) if !list_ends => 4.,
        (Kind::Heading(..), _) => 10.,
        _ => 14.,
    };
    let content: AnyElement = match &b.kind {
        Kind::Heading(level, inl) => {
            let (sz, rule) = match level {
                1 => (size * 1.85, true),
                2 => (size * 1.45, true),
                3 => (size * 1.2, false),
                4 => (size, false),
                _ => (size * 0.92, false),
            };
            let color = if *level >= 6 { th.dim } else { th.text };
            div()
                .when(!first, |d| d.pt(px(if *level <= 2 { 18. } else { 10. })))
                .child(
                    div()
                        .when(rule, |d| d.pb(px(6.)).border_b_1().border_color(th.border))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(inline_el(ix, inl, ctx, color, sz)),
                )
                .into_any_element()
        }
        Kind::Para(inl) if inl.text.is_empty() => div().h(px(size * 1.6)).into_any_element(),
        Kind::Para(inl) => inline_el(ix, inl, ctx, if b.quote > 0 { th.dim } else { th.text_ui }, size),
        Kind::Code { lang, text } => match diagram {
            Some(Ok(image)) => diagram_el(ix, image, ctx),
            Some(Err(e)) => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(code_el(lang, text, code, ctx))
                .child(div().text_size(px(12.5)).text_color(th.red).child(format!("Mermaid: {e}")))
                .into_any_element(),
            None => code_el(lang, text, code, ctx),
        },
        Kind::Table { align, head, rows } => table_el(ix, align, head, rows, ctx),
        Kind::Rule => div().py(px(8.)).child(div().h(px(1.)).bg(th.border)).into_any_element(),
        Kind::Html(h) => div().font_family(crate::icons::mono_family()).text_size(px(ctx.font_size)).text_color(th.faint).child(h.replace('\t', "    ")).into_any_element(),
        Kind::Images(imgs) => {
            let mut row = div().flex().flex_wrap().gap(px(8.));
            for (k, im) in imgs.iter().enumerate() {
                let path = match link_target(&im.src, &ctx.path) {
                    Target::File(p, _) => p,
                    _ => continue,
                };
                let alt = im.alt.clone();
                let th2 = th.clone();
                row = row.child(
                    img(path)
                        .id(("md-img", ix * 64 + k))
                        .max_w_full()
                        .max_h(px(480.))
                        .object_fit(ObjectFit::ScaleDown)
                        .with_fallback(move || div().text_size(px(13.)).text_color(th2.faint).italic().child(format!("[image: {alt}]")).into_any_element()),
                );
            }
            row.into_any_element()
        }
    };

    // Quote bars, list indent and the bullet column, then the content.
    let mut row = div().flex().w_full().max_w(px(COLUMN_W)).px(px(32.));
    for _ in 0..b.quote {
        row = row.child(div().w(px(3.)).flex_none().mr(px(12.)).bg(th.border_strong));
    }
    if b.depth > 1 {
        row = row.child(div().w(px(24. * (b.depth - 1) as f32)).flex_none());
    }
    if in_list {
        let marker: AnyElement = match b.bullet {
            Some(Bullet::Dot) => div().text_color(th.faint).child(if b.depth % 2 == 1 { "•" } else { "◦" }).into_any_element(),
            Some(Bullet::Num(n)) => div().text_color(th.faint).child(format!("{n}.")).into_any_element(),
            Some(Bullet::Task(done)) => div()
                .mt(px(size * 0.3))
                .size(px(size * 0.9))
                .rounded(px(3.))
                .border_1()
                .border_color(if done { th.accent } else { th.border_strong })
                .when(done, |d| d.bg(th.accent))
                .flex()
                .items_center()
                .justify_center()
                .when(done, |d| d.child(crate::icons::icon_el(crate::icons::CHECK, size * 0.7, th.bg)))
                .into_any_element(),
            None => div().into_any_element(),
        };
        row = row.child(div().w(px(24.)).flex_none().text_size(px(size)).line_height(relative(1.6)).child(marker));
    }
    let line = b.line;
    let on_source = ctx.on_source.clone();
    let row = row.child(div().flex_1().min_w_0().pb(px(gap)).child(content));
    div()
        .id(("md-block", ix))
        .w_full()
        .flex()
        .justify_center()
        .when(first, |d| d.pt(px(28.)))
        .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
            if ev.click_count == 2 {
                on_source(line, w, cx);
            }
        })
        .child(row)
        .into_any_element()
}

fn highlights(inl: &Inline, th: &Theme) -> (Vec<(Range<usize>, HighlightStyle)>, Vec<(Range<usize>, SharedString)>) {
    let mut hl = vec![];
    let mut fam = vec![];
    for (r, st) in &inl.spans {
        let mut h = HighlightStyle::default();
        if st.bold {
            h.font_weight = Some(FontWeight::BOLD);
        }
        if st.italic {
            h.font_style = Some(FontStyle::Italic);
        }
        if st.strike {
            h.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
        }
        if st.code {
            h.background_color = Some(th.side);
            h.color = Some(th.text);
            fam.push((r.clone(), crate::icons::mono_family()));
        }
        if st.link {
            h.color = Some(th.link);
            h.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(th.link.opacity(0.45)), wavy: false });
        }
        if h != HighlightStyle::default() {
            hl.push((r.clone(), h));
        }
    }
    (hl, fam)
}

fn inline_el(ix: usize, inl: &Inline, ctx: &Ctx, color: gpui::Hsla, size: f32) -> AnyElement {
    let (hl, fam) = highlights(inl, &ctx.th);
    let text = StyledText::new(SharedString::from(inl.text.clone())).with_highlights(hl).with_font_family_overrides(fam);
    let el = div().text_size(px(size)).line_height(relative(1.6)).text_color(color);
    if inl.links.is_empty() {
        return el.child(text).into_any_element();
    }
    let ranges: Vec<Range<usize>> = inl.links.iter().map(|(r, _)| r.clone()).collect();
    let dests: Vec<String> = inl.links.iter().map(|(_, d)| d.clone()).collect();
    let on_link = ctx.on_link.clone();
    el.child(InteractiveText::new(("md-text", ix), text).on_click(ranges, move |i, w, cx| {
        if let Some(d) = dests.get(i) {
            on_link(d.clone(), w, cx);
        }
    }))
    .into_any_element()
}

fn code_el(lang: &str, text: &str, toks: Option<&Vec<LineToks>>, ctx: &Ctx) -> AnyElement {
    let th = &ctx.th;
    let mut s = String::with_capacity(text.len());
    let mut hl: Vec<(Range<usize>, HighlightStyle)> = vec![];
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            s.push('\n');
        }
        let base = s.len();
        s.push_str(line);
        if let Some(t) = toks.and_then(|t| t.get(i)) {
            let mut at = base;
            for (len, tok) in t.iter() {
                let end = (at + *len as usize).min(s.len());
                if end > at {
                    let mut h = HighlightStyle { color: Some(tok.color), ..Default::default() };
                    if tok.bold {
                        h.font_weight = Some(FontWeight::BOLD);
                    }
                    if tok.italic {
                        h.font_style = Some(FontStyle::Italic);
                    }
                    hl.push((at..end, h));
                }
                at = end;
            }
        }
    }
    // Tabs as one space each, so the highlight byte ranges still line up.
    let s = s.replace('\t', " ");
    let text = StyledText::new(SharedString::from(s)).with_highlights(hl);
    div()
        .relative()
        .rounded(px(6.))
        .bg(th.side)
        .border_1()
        .border_color(th.border)
        .px(px(14.))
        .py(px(10.))
        .font_family(crate::icons::mono_family())
        .text_size(px(ctx.font_size))
        .line_height(relative(1.5))
        .text_color(th.text_ui)
        .child(text)
        .when(!lang.is_empty(), |d| {
            d.child(div().absolute().top(px(6.)).right(px(10.)).text_size(px(11.)).text_color(th.faint).child(lang.to_string()))
        })
        .into_any_element()
}

/// The diagram at its own size (shrunk to fit), on the code block colour.
fn diagram_el(ix: usize, image: &Arc<gpui::Image>, ctx: &Ctx) -> AnyElement {
    let th = &ctx.th;
    div()
        .rounded(px(6.))
        .bg(th.side)
        .border_1()
        .border_color(th.border)
        .p(px(12.))
        .flex()
        .justify_center()
        .child(img(image.clone()).id(("md-diagram", ix)).max_w_full().object_fit(ObjectFit::ScaleDown))
        .into_any_element()
}

fn table_el(ix: usize, align: &[Align], head: &[Inline], rows: &[Vec<Inline>], ctx: &Ctx) -> AnyElement {
    let th = &ctx.th;
    let size = prose_size(ctx) - 1.;
    let row_el = |cells: &[Inline], header: bool, r: usize| {
        let mut d = div().flex().w_full().when(r > 0 || !header, |d| d.border_t_1().border_color(th.border)).when(header, |d| d.bg(th.side).font_weight(FontWeight::SEMIBOLD));
        for (c, cell) in cells.iter().enumerate() {
            let a = align.get(c).copied().unwrap_or(Align::Left);
            d = d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(5.))
                    .flex()
                    .when(c > 0, |d| d.border_l_1().border_color(th.border))
                    .when(a == Align::Center, |d| d.justify_center())
                    .when(a == Align::Right, |d| d.justify_end())
                    .child(inline_el(ix * 1000 + r * 32 + c, cell, ctx, if header { th.text } else { th.text_ui }, size)),
            );
        }
        d
    };
    let mut t = div().w_full().rounded(px(6.)).border_1().border_color(th.border).overflow_hidden().child(row_el(head, true, 0));
    for (r, cells) in rows.iter().enumerate() {
        t = t.child(row_el(cells, false, r + 1));
    }
    t.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(b: &Block) -> &Inline {
        match &b.kind {
            Kind::Para(i) | Kind::Heading(_, i) => i,
            k => panic!("not text: {k:?}"),
        }
    }

    fn styled<'a>(i: &'a Inline, f: impl Fn(&Style) -> bool) -> Vec<&'a str> {
        i.spans.iter().filter(|(_, s)| f(s)).map(|(r, _)| &i.text[r.clone()]).collect()
    }

    #[test]
    fn markdown_blocks_keep_their_text_styles_and_source_lines() {
        let src = "# Title *here*\n\nSome **bold**, _em_, `code` and ~~gone~~\nwrapped [a link](https://x.io).\n\n---\n\n```rust\nfn main() {}\n```\n";
        let b = parse(src);
        assert_eq!(b.len(), 4, "{b:#?}");
        assert!(matches!(&b[0].kind, Kind::Heading(1, i) if i.text == "Title here"));
        assert_eq!(styled(para(&b[0]), |s| s.italic), ["here"]);
        let p = para(&b[1]);
        // A soft line break reads as a space.
        assert_eq!(p.text, "Some bold, em, code and gone wrapped a link.");
        assert_eq!(styled(p, |s| s.bold), ["bold"]);
        assert_eq!(styled(p, |s| s.italic), ["em"]);
        assert_eq!(styled(p, |s| s.code), ["code"]);
        assert_eq!(styled(p, |s| s.strike), ["gone"]);
        assert_eq!(styled(p, |s| s.link), ["a link"]);
        assert_eq!(p.links.len(), 1);
        assert_eq!((&p.text[p.links[0].0.clone()], p.links[0].1.as_str()), ("a link", "https://x.io"));
        // Spans cover the text end to end.
        assert_eq!(p.spans.first().unwrap().0.start, 0);
        assert_eq!(p.spans.last().unwrap().0.end, p.text.len());
        assert!(p.spans.windows(2).all(|w| w[0].0.end == w[1].0.start));
        assert_eq!(b[2].kind, Kind::Rule);
        assert_eq!(b[3].kind, Kind::Code { lang: "rust".into(), text: "fn main() {}".into() });
        assert_eq!(b.iter().map(|b| b.line).collect::<Vec<_>>(), [0, 2, 5, 7]);
    }

    #[test]
    fn markdown_lists_and_quotes_flatten_with_depth_and_bullets() {
        let src = "- a\n- b\n  1. one\n  2. two\n- [x] done\n- [ ] todo\n\n> quoted\n> > deeper\n\n3. three\n4. four\n";
        let b = parse(src);
        let got: Vec<(String, u8, u8, Option<Bullet>)> = b.iter().map(|b| (para(b).text.clone(), b.quote, b.depth, b.bullet)).collect();
        let want = [
            ("a", 0, 1, Some(Bullet::Dot)),
            ("b", 0, 1, Some(Bullet::Dot)),
            ("one", 0, 2, Some(Bullet::Num(1))),
            ("two", 0, 2, Some(Bullet::Num(2))),
            ("done", 0, 1, Some(Bullet::Task(true))),
            ("todo", 0, 1, Some(Bullet::Task(false))),
            ("quoted", 1, 0, None),
            ("deeper", 2, 0, None),
            ("three", 0, 1, Some(Bullet::Num(3))),
            ("four", 0, 1, Some(Bullet::Num(4))),
        ];
        assert_eq!(got, want.map(|(t, q, d, bu)| (t.to_string(), q, d, bu)));
        assert_eq!(b[2].line, 2);
        assert_eq!(b[7].line, 8);
    }

    #[test]
    fn markdown_tables_and_image_rows() {
        let src = "| Name | Size |\n|:-----|-----:|\n| a.rs | **1** |\n| b.rs | 2 |\n\n![shot](img/a.png) ![two](b.png)\n\n![badge](https://x.io/b.svg) text\n";
        let b = parse(src);
        let Kind::Table { align, head, rows } = &b[0].kind else { panic!("{:?}", b[0].kind) };
        assert_eq!(align, &[Align::Left, Align::Right]);
        assert_eq!(head.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Name", "Size"]);
        assert_eq!(rows.len(), 2);
        assert_eq!(styled(&rows[0][1], |s| s.bold), ["1"]);
        assert_eq!(
            b[1].kind,
            Kind::Images(vec![ImageRef { src: "img/a.png".into(), alt: "shot".into() }, ImageRef { src: "b.png".into(), alt: "two".into() }])
        );
        // Remote images, or images in running text, read as their alt text.
        let p = para(&b[2]);
        assert_eq!(p.text, "badge text");
        assert_eq!(b[2].line, 7);
    }

    #[test]
    fn markdown_links_resolve_to_urls_files_and_anchors() {
        let from = Path::new("/ws/docs/guide.md");
        assert_eq!(link_target("https://a.io/x", from), Target::Url("https://a.io/x".into()));
        assert_eq!(link_target("mailto:me@a.io", from), Target::Url("mailto:me@a.io".into()));
        assert_eq!(link_target("#Getting-Started", from), Target::Anchor("getting-started".into()));
        assert_eq!(link_target("../README.md", from), Target::File(PathBuf::from("/ws/README.md"), None));
        assert_eq!(link_target("api.md#auth", from), Target::File(PathBuf::from("/ws/docs/api.md"), Some("auth".into())));
        assert_eq!(link_target("/ws/x%20y.md", from), Target::File(PathBuf::from("/ws/x y.md"), None));
        assert_eq!(link_target("100%é.md", from), Target::File(PathBuf::from("/ws/docs/100%é.md"), None));
        assert_eq!(slug("Supported Features & Best–Practices"), "supported-features--bestpractices");
        assert_eq!(slug("API v2.0 (beta)"), "api-v20-beta");
    }

    #[test]
    fn markdown_source_lines_map_to_blocks() {
        let b = parse("# A\n\npara\nmore\n\n- x\n- y\n");
        // lines:  0 '# A', 2-3 para, 5 x, 6 y
        assert_eq!((0..8).map(|l| block_at_line(&b, l)).collect::<Vec<_>>(), [0, 0, 1, 1, 1, 2, 3, 3]);
        assert_eq!(block_at_line(&[], 4), 0);
    }

    #[test]
    fn markdown_file_types() {
        assert!(is_markdown(Path::new("README.md")));
        assert!(is_markdown(Path::new("a/b.Markdown")));
        assert!(!is_markdown(Path::new("main.rs")));
        assert!(!is_markdown(Path::new("md")));
    }

    #[test]
    fn mermaid_fences_render_to_svg_or_say_why_not() {
        let ok = render_mermaid("flowchart LR\n  A[Source] -->|toggle| B[Rendered]\n", true, "#202020").unwrap();
        assert!(ok.starts_with("<svg") || ok.contains("<svg"), "{ok:.80}");
        // Labels are SVG text (GPUI's SVG renderer can't draw HTML labels).
        assert!(ok.contains("Rendered") && !ok.contains("foreignObject"));
        // The diagram sits on the code block's colour, not the renderer's own.
        assert!(ok.contains("#202020"));
        // Bad input: the renderer's own message, to show under the source.
        let e = render_mermaid("not a diagram at all", false, "#ffffff").unwrap_err();
        assert!(e.contains("1:1"), "{e}");
        assert!(render_mermaid("flowchart LR\n  A --> \n", true, "#202020").is_err());
    }

    #[test]
    fn the_view_draws_mermaid_blocks_and_reuses_them_across_edits() {
        let syn = crate::syntax::Syntax::new(crate::syntax::BUILTIN_THEME);
        let src = "# Flow\n\n```mermaid\nsequenceDiagram\n  A->>B: hi\n```\n\n```rust\nfn x() {}\n```\n";
        let mut pv = Preview::default();
        pv.refresh(1, || src.to_string(), &syn, true, "#202020");
        assert!(matches!(pv.diagram(1), Some(Ok(_))));
        assert!(pv.diagram(2).is_none(), "plain code stays code");
        let first = pv.diagram(1).unwrap().clone().unwrap();
        // An edit elsewhere: same diagram source, same image (not re-rendered).
        pv.refresh(2, || src.replace("# Flow", "# Flow chart"), &syn, true, "#202020");
        assert!(std::sync::Arc::ptr_eq(&first, pv.diagram(1).unwrap().as_ref().unwrap()));
        // A theme change re-renders it.
        pv.refresh(2, || unreachable!("text unchanged"), &syn, false, "#ffffff");
        assert!(!std::sync::Arc::ptr_eq(&first, pv.diagram(1).unwrap().as_ref().unwrap()));
    }
}

//! Syntax highlighting shared by editors and the review diff view.
//!
//! Editors highlight incrementally: parser state is checkpointed every `CHUNK` lines so an
//! edit only invalidates what follows it, and only the visible lines (plus the walk from the
//! nearest checkpoint) are highlighted each frame. A small per-frame budget keeps extending
//! the checkpoints in the background so far jumps stay exact, and after an edit it stops as
//! soon as the parser state matches the one from before the edit (see `HlCache`).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui::{Hsla, rgb};
use ropey::Rope;
use syntect::highlighting::{FontStyle, HighlightIterator, HighlightState, Highlighter, Theme};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

const CHUNK: usize = 64;
/// If the nearest exact checkpoint is further back than this, start an approximate parse
/// a little above the viewport instead of freezing the UI; background work fixes it up.
const MAX_WALK: usize = 3000;
const APPROX_LEAD: usize = 200;
const MAX_LINE_CHARS: usize = 4000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tok {
    pub color: Hsla,
    pub bold: bool,
    pub italic: bool,
}

/// Styled runs for one line: (byte length, style).
pub type LineToks = Arc<Vec<(u32, Tok)>>;

pub struct Syntax {
    set: OnceLock<SyntaxSet>,
    pub theme: Theme,
}

/// Colours of a few scopes, used by the editor's bracket-pair and semantic passes.
#[derive(Clone, Copy)]
pub struct Probe {
    pub fg: Hsla,
    pub string: Hsla,
    pub comment: Hsla,
    pub ty: Hsla,
    pub constant: Hsla,
}

pub const BUILTIN_THEME: &str = "Slate Warm";

/// Warm dark theme matched to the UI palette: orange keywords, tan types, sage strings,
/// soft-blue functions, gray italic comments.
pub fn slate_warm() -> Theme {
    use std::str::FromStr;
    use syntect::highlighting::{Color, ScopeSelectors, StyleModifier, ThemeItem, ThemeSettings};
    let c = |v: u32| Color { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8, a: 0xff };
    let item = |sel: &str, fg: u32, fs: Option<FontStyle>| ThemeItem {
        scope: ScopeSelectors::from_str(sel).expect(sel),
        style: StyleModifier { foreground: Some(c(fg)), background: None, font_style: fs },
    };
    const FG: u32 = 0xe8e4dd;
    const KW: u32 = 0xe58a67;
    const TY: u32 = 0xe2c686;
    const STR: u32 = 0x8fc49d;
    const COM: u32 = 0x5a5a58;
    const FN: u32 = 0xaac7ec;
    const NUM: u32 = 0xc9a7e3;
    let it = Some(FontStyle::ITALIC);
    let bold = Some(FontStyle::BOLD);
    Theme {
        name: Some(BUILTIN_THEME.into()),
        author: None,
        settings: ThemeSettings {
            foreground: Some(c(FG)),
            background: Some(c(0x262624)),
            caret: Some(c(KW)),
            line_highlight: Some(c(0x2e2e2c)),
            selection: Some(c(0x4a3f38)),
            ..Default::default()
        },
        scopes: vec![
            item("comment, punctuation.definition.comment", COM, it),
            item("string, punctuation.definition.string, string.quoted", STR, None),
            item("constant.character.escape, string.regexp", 0xd7b98a, None),
            item("constant.numeric", NUM, None),
            item("constant.language", KW, None),
            item("keyword, storage, storage.type, storage.modifier, keyword.control, keyword.other, keyword.declaration, variable.language, support.type.primitive, storage.type.primitive", KW, None),
            item("keyword.operator, punctuation, meta.brace, punctuation.accessor", FG, None),
            item("keyword.operator.word, keyword.operator.new, keyword.operator.logical.python", KW, None),
            item("entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, entity.name.trait, entity.name.union, entity.name.interface, entity.other.inherited-class, support.type, support.class, storage.type.class.python", TY, None),
            item("entity.name.function, support.function, meta.function-call entity.name.function, variable.function, entity.name.macro, support.macro, meta.macro", FN, None),
            item("constant.other, variable.other.constant, entity.name.constant, support.constant", TY, None),
            item("entity.other.attribute-name, meta.attribute entity.name", TY, None),
            item("entity.name.tag, meta.tag.sgml", KW, None),
            item("entity.name.namespace, entity.name.module, meta.path", FG, None),
            item("variable.parameter", FG, None),
            item("support.type.property-name, meta.mapping.key string, entity.name.tag.yaml", FN, None),
            item("markup.heading, markup.heading punctuation.definition.heading, entity.name.section", KW, bold),
            item("markup.bold", FG, bold),
            item("markup.italic", FG, it),
            item("markup.raw, markup.inline.raw", STR, None),
            item("markup.underline.link, string.other.link", FN, None),
            item("markup.inserted", STR, None),
            item("markup.deleted, invalid", 0xe5675f, None),
            item("markup.changed", TY, None),
            item("meta.diff.range, meta.diff.header", FN, None),
        ],
    }
}

impl Syntax {
    pub fn new(theme_name: &str) -> Arc<Syntax> {
        let theme = if theme_name == BUILTIN_THEME {
            slate_warm()
        } else {
            let themes = two_face::theme::LazyThemeSet::from(two_face::theme::extra());
            themes.get(theme_name).cloned().unwrap_or_else(slate_warm)
        };
        let s = Arc::new(Syntax { set: OnceLock::new(), theme });
        // Loading the syntax set takes ~100 ms; do it off the UI thread.
        let s2 = s.clone();
        std::thread::spawn(move || {
            s2.set();
        });
        s
    }

    pub fn probe(&self) -> Probe {
        use syntect::parsing::Scope;
        let hl = Highlighter::new(&self.theme);
        let col = |scopes: &[&str]| -> Hsla {
            let st: Vec<Scope> = scopes.iter().filter_map(|s| Scope::new(s).ok()).collect();
            conv_color(hl.style_for_stack(&st).foreground)
        };
        Probe {
            fg: self.foreground(),
            string: col(&["source", "string.quoted.double"]),
            comment: col(&["source", "comment.line"]),
            ty: col(&["source", "entity.name.type"]),
            constant: col(&["source", "constant.other"]),
        }
    }

    pub fn theme_names() -> Vec<String> {
        let themes = two_face::theme::LazyThemeSet::from(two_face::theme::extra());
        let mut v = vec![BUILTIN_THEME.to_string()];
        v.extend(themes.theme_names().map(str::to_string));
        v
    }

    pub fn set(&self) -> &SyntaxSet {
        self.set.get_or_init(two_face::syntax::extra_newlines)
    }

    pub fn ready(&self) -> bool {
        self.set.get().is_some()
    }

    pub fn find(&self, path: &Path, first_line: &str) -> Option<&SyntaxReference> {
        let ss = self.set();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        ss.find_syntax_by_extension(name)
            .or_else(|| ss.find_syntax_by_extension(ext))
            .or_else(|| ss.find_syntax_by_first_line(first_line))
            .filter(|s| s.name != "Plain Text")
    }

    pub fn background(&self) -> Option<Hsla> {
        self.theme.settings.background.map(conv_color)
    }

    pub fn foreground(&self) -> Hsla {
        self.theme.settings.foreground.map(conv_color).unwrap_or_else(|| Hsla::from(rgb(0xdcdfe4)))
    }

    /// One-shot highlight of a markdown code block, by its fence's language
    /// (`rust`, `py`, `console`, …).
    pub fn highlight_code(&self, lang: &str, lines: &[&str]) -> Option<Vec<LineToks>> {
        let lang = match lang.to_ascii_lowercase().as_str() {
            "" => return None,
            "console" | "shell" | "sh" | "zsh" | "shell-session" => "bash".to_string(),
            "py" | "python3" => "python".to_string(),
            "js" | "jsx" => "javascript".to_string(),
            "ts" | "tsx" => "typescript".to_string(),
            "yml" => "yaml".to_string(),
            l => l.to_string(),
        };
        let syntax = self.set().find_syntax_by_token(&lang)?;
        self.highlight_with(syntax, lines)
    }

    /// One-shot highlight of a whole side of a diff (used by the review view).
    pub fn highlight_lines(&self, path: &str, lines: &[&str]) -> Option<Vec<LineToks>> {
        let syntax = self.find(Path::new(path), lines.first().copied().unwrap_or(""))?;
        self.highlight_with(syntax, lines)
    }

    fn highlight_with(&self, syntax: &SyntaxReference, lines: &[&str]) -> Option<Vec<LineToks>> {
        let hl = Highlighter::new(&self.theme);
        let mut ps = ParseState::new(syntax);
        let mut hs = HighlightState::new(&hl, ScopeStack::new());
        let ss = self.set();
        let mut buf = String::new();
        let mut out = Vec::with_capacity(lines.len());
        for line in lines {
            buf.clear();
            buf.push_str(line);
            buf.push('\n');
            out.push(highlight_one(&buf, line.len(), &mut ps, &mut hs, &hl, ss));
        }
        Some(out)
    }
}

pub fn conv_color(c: syntect::highlighting::Color) -> Hsla {
    Hsla::from(gpui::rgba(((c.r as u32) << 24) | ((c.g as u32) << 16) | ((c.b as u32) << 8) | (if c.a == 0 { 255 } else { c.a }) as u32))
}

fn highlight_one(
    buf: &str,
    text_len: usize,
    ps: &mut ParseState,
    hs: &mut HighlightState,
    hl: &Highlighter,
    ss: &SyntaxSet,
) -> LineToks {
    if buf.len() > MAX_LINE_CHARS {
        return Arc::new(vec![]);
    }
    let Ok(ops) = ps.parse_line(buf, ss) else { return Arc::new(vec![]) };
    let mut out = Vec::new();
    let mut left = text_len;
    for (style, piece) in HighlightIterator::new(hs, &ops, buf, hl) {
        let n = piece.len().min(left);
        if n == 0 {
            continue;
        }
        left -= n;
        out.push((
            n as u32,
            Tok {
                color: conv_color(style.foreground),
                bold: style.font_style.contains(FontStyle::BOLD),
                italic: style.font_style.contains(FontStyle::ITALIC),
            },
        ));
    }
    Arc::new(out)
}

/// An exact parser state at the start of `line`, from walk `run`.
struct Cp {
    line: usize,
    run: u32,
    ps: ParseState,
    hs: HighlightState,
}

/// A line's tokens. `run` names the walk that produced them (0: an
/// approximate one); `fresh` is false once an edit above may have changed them.
#[derive(Clone)]
struct Line {
    toks: LineToks,
    fresh: bool,
    run: u32,
}

struct Near {
    line: usize,
    /// 0 if the state came from an approximate walk.
    run: u32,
    ps: ParseState,
    hs: HighlightState,
}

enum Stop {
    End,
    Budget,
    Converged,
}

/// Incremental highlighting state for one document.
///
/// Line tokens live in a vector indexed by line. An edit splices it, so lines
/// below keep their tokens and move with their text, and marks everything from
/// the edit down as stale. The viewport (`get`) only takes fresh lines and
/// re-highlights the rest; decoration such as the minimap (`get_display`)
/// shows stale ones until background `work` refreshes them.
///
/// Checkpoints below an edit are kept, moved with their text, as `pending`.
/// When the walk from the edit reaches one with an identical parser state, the
/// edit's effect has ended: every line after it that the same earlier walk
/// produced is still right, so it turns fresh without being parsed again.
/// Walks are numbered (`run`) so this never revives a line from another walk,
/// whose state there may differ.
pub struct HlCache {
    syntax_name: Option<String>,
    resolved: bool,
    /// Exact for the current text, in line order. The last is the frontier:
    /// every line above it is fresh and exact.
    cps: Vec<Cp>,
    /// Checkpoints from before the latest edits, below the frontier, in line
    /// order and moved with their text; trusted only once a walk matches one.
    pending: VecDeque<Cp>,
    lines: Vec<Option<Line>>,
    /// Parser state at the start of the line last edited, so typing on one
    /// line re-highlights from there rather than from the checkpoint before it.
    near: Option<Near>,
    last_edit: Option<usize>,
    /// The last walk number handed out.
    last_run: u32,
    /// Walks numbered up to this one ran before the latest edit.
    edit_run: u32,
    /// Lines run through the parser so far (for tests and benchmarks).
    pub highlighted: u64,
}

impl HlCache {
    pub fn new() -> Self {
        HlCache {
            syntax_name: None,
            resolved: false,
            cps: vec![],
            pending: VecDeque::new(),
            lines: vec![],
            near: None,
            last_edit: None,
            last_run: 0,
            edit_run: 0,
            highlighted: 0,
        }
    }

    /// Call after every edit: lines `first..=old_last` (0-based) were replaced
    /// by `first..=new_last`.
    pub fn edited(&mut self, first: usize, old_last: usize, new_last: usize) {
        if first < self.lines.len() {
            let end = (old_last + 1).min(self.lines.len());
            self.lines.splice(first..end, std::iter::repeat_n(None, new_last + 1 - first));
        }
        for line in self.lines.iter_mut().skip(first).flatten() {
            line.fresh = false;
        }
        // A checkpoint holds the state at the start of its line: still exact at
        // or above `first`, gone inside the edit, moved and pending below it.
        let keep = self.cps.partition_point(|c| c.line <= first);
        let below: Vec<Cp> = self.cps.drain(keep..).chain(self.pending.drain(..)).collect();
        for mut c in below {
            if c.line > old_last {
                c.line = c.line - old_last + new_last;
            } else if c.line > first {
                continue;
            }
            self.pending.push_back(c);
        }
        if self.near.as_ref().is_some_and(|n| n.line > first) {
            self.near = None;
        }
        self.edit_run = self.last_run;
        self.last_edit = Some(first);
    }

    pub fn reset(&mut self) {
        *self = HlCache::new();
    }

    /// Nothing highlighted yet (so edits need not be reported).
    pub fn is_unused(&self) -> bool {
        self.lines.is_empty()
    }

    fn resolve<'a>(&mut self, syn: &'a Syntax, path: &Path, rope: &Rope) -> Option<&'a SyntaxReference> {
        if !syn.ready() {
            return None;
        }
        if !self.resolved {
            self.resolved = true;
            let first: String = rope.lines().next().map(|l| l.chars().take(200).collect()).unwrap_or_default();
            self.syntax_name = syn.find(path, &first).map(|s| s.name.clone());
        }
        let name = self.syntax_name.as_deref()?;
        syn.set().find_syntax_by_name(name)
    }

    /// Size the line vector and make sure there is a checkpoint at line 0.
    fn prepare(&mut self, syntax: &SyntaxReference, hl: &Highlighter, n_lines: usize) {
        self.lines.resize_with(n_lines, || None);
        if self.cps.is_empty() {
            self.last_run += 1;
            self.cps.push(Cp { line: 0, run: self.last_run, ps: ParseState::new(syntax), hs: HighlightState::new(hl, ScopeStack::new()) });
        }
    }

    /// The number for a walk that continues from a state walk `g` produced:
    /// `g` itself if no edit came since `g` began, so the two read as one walk.
    fn run_from(&mut self, g: u32) -> u32 {
        if g > self.edit_run {
            g
        } else {
            self.last_run += 1;
            self.last_run
        }
    }

    fn is_fresh(&self, l: usize) -> bool {
        self.lines[l].as_ref().is_some_and(|x| x.fresh)
    }

    fn collect(&self, a: usize, b: usize) -> Vec<Option<LineToks>> {
        self.lines[a..b].iter().map(|e| e.as_ref().map(|x| x.toks.clone())).collect()
    }

    /// Styled runs for lines `a..b` (clamped), exact for the current text.
    /// Missing entries mean plain text.
    pub fn get(&mut self, syn: &Syntax, path: &Path, rope: &Rope, a: usize, b: usize) -> Vec<Option<LineToks>> {
        let n_lines = rope.len_lines();
        let b = b.min(n_lines);
        if a >= b {
            return vec![];
        }
        let Some(syntax) = self.resolve(syn, path, rope) else { return vec![None; b - a] };
        let hl = Highlighter::new(&syn.theme);
        let ss = syn.set();
        self.prepare(syntax, &hl, n_lines);
        loop {
            // Lines above the first stale one are already exact: start there.
            let Some(f) = (a..b).find(|&l| !self.is_fresh(l)) else { return self.collect(a, b) };
            // Where to start parsing: the closest exact state (a checkpoint, or
            // the edited line); else the edited line's approximate state; else a
            // fresh parse a little above `f`, which background work corrects later.
            let k = self.cps.partition_point(|c| c.line <= f) - 1;
            let cp_line = self.cps[k].line;
            let cp_ok = f - cp_line <= MAX_WALK;
            let near = self.near.as_ref().filter(|n| cp_line < n.line && n.line <= f && f - n.line <= MAX_WALK);
            let near = near.filter(|n| n.run != 0 || !cp_ok).map(|n| (n.line, n.run, n.ps.clone(), n.hs.clone()));
            let (start, run, frontier, ps, hs) = match near {
                Some((line, 0, ps, hs)) => (line, 0, false, ps, hs),
                Some((line, g, ps, hs)) => (line, self.run_from(g), false, ps, hs),
                None if cp_ok => {
                    let (g, ps, hs) = (self.cps[k].run, self.cps[k].ps.clone(), self.cps[k].hs.clone());
                    (cp_line, self.run_from(g), k + 1 == self.cps.len(), ps, hs)
                }
                None => (f.saturating_sub(APPROX_LEAD), 0, false, ParseState::new(syntax), HighlightState::new(&hl, ScopeStack::new())),
            };
            if !matches!(self.walk(rope, &hl, ss, start, run, frontier, ps, hs, f, b, &mut || false), Stop::Converged) {
                return self.collect(a, b);
            }
        }
    }

    /// Like `get`, but shows lines' last known tokens even if an edit above
    /// made them stale; only highlights when some line has none at all. For
    /// decoration (the minimap), where a few frames of stale colour beat
    /// re-highlighting hundreds of lines on every keystroke.
    pub fn get_display(&mut self, syn: &Syntax, path: &Path, rope: &Rope, a: usize, b: usize) -> Vec<Option<LineToks>> {
        let n_lines = rope.len_lines();
        let b = b.min(n_lines);
        if a >= b || !syn.ready() {
            return self.get(syn, path, rope, a, b);
        }
        self.lines.resize_with(n_lines, || None);
        // Highlight only the span of lines that have no tokens at all.
        let missing = |l: &usize| self.lines[*l].is_none();
        if let (Some(m0), Some(m1)) = ((a..b).find(missing), (a..b).rev().find(missing)) {
            self.get(syn, path, rope, m0, m1 + 1);
        }
        self.collect(a, b)
    }

    /// Make every line exact, extending checkpoints, for up to `budget`.
    /// Returns true if more work remains.
    pub fn work(&mut self, syn: &Syntax, path: &Path, rope: &Rope, budget: Duration) -> bool {
        let t0 = Instant::now();
        self.work_until(syn, path, rope, &mut || t0.elapsed() > budget)
    }

    /// `work`, stopping when `stop` says so; it is asked after each new checkpoint.
    fn work_until(&mut self, syn: &Syntax, path: &Path, rope: &Rope, stop: &mut dyn FnMut() -> bool) -> bool {
        let Some(syntax) = self.resolve(syn, path, rope) else { return !syn.ready() };
        let n_lines = rope.len_lines();
        let hl = Highlighter::new(&syn.theme);
        let ss = syn.set();
        self.prepare(syntax, &hl, n_lines);
        loop {
            let c = self.cps.last().unwrap();
            let start = c.line;
            if self.lines[start..].iter().all(|e| e.as_ref().is_some_and(|x| x.fresh && x.run != 0)) {
                return false;
            }
            let (g, ps, hs) = (c.run, c.ps.clone(), c.hs.clone());
            let run = self.run_from(g);
            match self.walk(rope, &hl, ss, start, run, true, ps, hs, start, n_lines, stop) {
                Stop::End => return false,
                Stop::Budget => return true,
                Stop::Converged if stop() => return true,
                Stop::Converged => {}
            }
        }
    }

    /// Parse lines `start..end` from state (`ps`, `hs`), which walk `run`
    /// produced (0: approximate), storing each line's tokens (only from `f` on
    /// if approximate). A walk from the frontier also extends the checkpoints,
    /// checking `stop` after each, and stops early if it meets a pending one
    /// with its state (`Converged`: the frontier has moved).
    #[allow(clippy::too_many_arguments)]
    fn walk(
        &mut self,
        rope: &Rope,
        hl: &Highlighter,
        ss: &SyntaxSet,
        start: usize,
        run: u32,
        frontier: bool,
        mut ps: ParseState,
        mut hs: HighlightState,
        f: usize,
        end: usize,
        stop: &mut dyn FnMut() -> bool,
    ) -> Stop {
        let mut buf = String::new();
        let mut last_cp = start;
        for l in start..end {
            if frontier && l > start {
                while self.pending.front().is_some_and(|c| c.line < l) {
                    self.pending.pop_front();
                }
                if let Some(c) = self.pending.front().filter(|c| c.line == l) {
                    if c.ps == ps && c.hs == hs {
                        self.converge();
                        return Stop::Converged;
                    }
                    self.pending.pop_front();
                }
                if l - last_cp == CHUNK {
                    self.cps.push(Cp { line: l, run, ps: ps.clone(), hs: hs.clone() });
                    last_cp = l;
                    if stop() {
                        return Stop::Budget;
                    }
                }
            }
            if Some(l) == self.last_edit && self.near.as_ref().is_none_or(|n| n.line != l || (run != 0 && n.run == 0)) {
                self.near = Some(Near { line: l, run, ps: ps.clone(), hs: hs.clone() });
            }
            line_text(rope, l, &mut buf);
            let len = buf.trim_end_matches(['\n', '\r']).len();
            let toks = highlight_one(&buf, len, &mut ps, &mut hs, hl, ss);
            self.highlighted += 1;
            // Lines above `f` came from an exact walk: keep them too.
            if run != 0 || l >= f {
                if let Some(slot) = self.lines.get_mut(l) {
                    *slot = Some(Line { toks, fresh: true, run });
                }
            }
        }
        Stop::End
    }

    /// The frontier walk just reached the first pending checkpoint with the
    /// same state. Revive the lines its walk produced from there on, and adopt
    /// the checkpoints among them.
    fn converge(&mut self) {
        let Some(c) = self.pending.front() else { return };
        let (from, g) = (c.line, c.run);
        let mut r = from;
        while let Some(Some(line)) = self.lines.get_mut(r) {
            if line.run != g {
                break;
            }
            line.fresh = true;
            r += 1;
        }
        // A checkpoint at `r` is exact too: it is the state after line `r - 1`.
        while let Some(c) = self.pending.pop_front_if(|c| c.line <= r) {
            if c.run == g {
                self.cps.push(c);
            }
        }
    }
}

fn line_text(rope: &Rope, l: usize, buf: &mut String) {
    buf.clear();
    if l < rope.len_lines() {
        for chunk in rope.line(l).chunks() {
            buf.push_str(chunk);
        }
    }
    if !buf.ends_with('\n') {
        buf.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syn() -> Arc<Syntax> {
        let s = Syntax::new(BUILTIN_THEME);
        s.set();
        s
    }

    /// Multi-line constructs (strings, block comments, raw strings) so an edit
    /// on one line can change the highlighting of the lines after it.
    const SRC: &str = r##"/// Docs for the thing.
pub struct Thing { name: String, n: u32 }

impl Thing {
    /* a block comment
       spanning lines */
    pub fn new(name: &str) -> Self {
        let s = "a string
that spans lines";
        let r = r#"raw "quoted"
text"#;
        Thing { name: format!("{name}{s}{r}"), n: 0x1f }
    }
}

"##;

    /// Apply an edit the way `Doc::splice` does and return the line span it
    /// reports to the cache.
    fn splice(rope: &mut Rope, at: usize, remove: usize, insert: &str) -> (usize, usize, usize) {
        let first = rope.char_to_line(at.saturating_sub(1));
        let old_last = rope.char_to_line(at + remove);
        rope.remove(at..at + remove);
        rope.insert(at, insert);
        let new_last = rope.char_to_line(at + insert.chars().count());
        (first, old_last, new_last)
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    #[test]
    fn incremental_highlight_matches_fresh_under_random_edits() {
        let syn = syn();
        let path = Path::new("t.rs");
        const SNIPPETS: &[&str] = &["\"", "/*", "*/", "\n", "x", "}\n", "r#\"", "\n\n", "// ", "\"#"];
        for seed in 1..=4u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut rope = Rope::from_str(&SRC.repeat(12));
            let mut hl = HlCache::new();
            hl.get(&syn, path, &rope, 0, rope.len_lines());
            for op in 0..90 {
                let len = rope.len_chars();
                let at = rng.below(len + 1);
                let span = if rng.below(3) == 0 {
                    let remove = rng.below(6).min(len - at);
                    splice(&mut rope, at, remove, "")
                } else {
                    splice(&mut rope, at, 0, SNIPPETS[rng.below(SNIPPETS.len())])
                };
                hl.edited(span.0, span.1, span.2);
                // Background work that stops part-way, as it does between frames.
                if rng.below(3) == 0 {
                    let mut left = 1 + rng.below(4);
                    hl.work_until(&syn, path, &rope, &mut || {
                        left -= 1;
                        left == 0
                    });
                }
                // Typing: a few more keys on the same line, each repainting the viewport.
                let n = rope.len_lines();
                let a = rng.below(n);
                let want = HlCache::new().get(&syn, path, &rope, a, a + 40);
                assert_eq!(hl.get(&syn, path, &rope, a, a + 40), want, "seed {seed} op {op}: viewport at {a}");
                if op % 30 == 29 {
                    while hl.work(&syn, path, &rope, Duration::from_secs(5)) {}
                    let fresh = HlCache::new().get(&syn, path, &rope, 0, n);
                    assert_eq!(hl.get_display(&syn, path, &rope, 0, n), fresh, "seed {seed} op {op}: after background work");
                }
            }
        }
    }

    #[test]
    fn display_reuses_stale_lines_and_follows_line_shifts() {
        let syn = syn();
        let path = Path::new("t.rs");
        let mut rope = Rope::from_str(&SRC.repeat(60));
        let n = rope.len_lines();
        let mut hl = HlCache::new();
        let old = hl.get(&syn, path, &rope, 0, n);

        // Press Enter at the start of line 100: everything below moves down one.
        let at = rope.line_to_char(100);
        let span = splice(&mut rope, at, 0, "\n");
        hl.edited(span.0, span.1, span.2);
        // The editor paints its viewport (exact) before the minimap.
        hl.get(&syn, path, &rope, 90, 130);
        let done = hl.highlighted;
        let shown = hl.get_display(&syn, path, &rope, 0, n + 1);
        assert_eq!(hl.highlighted, done, "the minimap must not re-highlight after an edit");
        for l in 200..400 {
            let (now, was) = (shown[l + 1].as_ref().unwrap(), old[l].as_ref().unwrap());
            assert!(Arc::ptr_eq(now, was), "line {l} did not move down with its text");
        }

        // Typing on that line: the viewport walk starts at the edited line,
        // not at the checkpoint before it.
        let vp = 80..120; // caret mid-viewport, as in the editor
        hl.get(&syn, path, &rope, vp.start, vp.end);
        for c in "let x = 1;".chars() {
            let at = rope.line_to_char(100) + rope.line(100).len_chars() - 1;
            let span = splice(&mut rope, at, 0, &c.to_string());
            hl.edited(span.0, span.1, span.2);
            let before = hl.highlighted;
            hl.get(&syn, path, &rope, vp.start, vp.end);
            // Only the edited line and those below it in the viewport.
            assert!(hl.highlighted - before <= (vp.end - 100) as u64 + 1, "walked {} lines for one key", hl.highlighted - before);
        }
        let fresh = HlCache::new().get(&syn, path, &rope, vp.start, vp.end);
        assert_eq!(hl.get(&syn, path, &rope, vp.start, vp.end), fresh);
    }

    #[test]
    fn typing_far_from_checkpoints_walks_only_from_the_edited_line() {
        // Jumped deep into a big file before background work got there: the
        // first paint is approximate, but each key after it should cost only
        // the lines from the caret down, not another approximate lead-in.
        let syn = syn();
        let path = Path::new("t.rs");
        let mut rope = Rope::from_str(&SRC.repeat(250));
        assert!(rope.len_lines() > MAX_WALK + 500);
        let (caret, vp) = (MAX_WALK + 300, MAX_WALK + 280..MAX_WALK + 320);
        let mut hl = HlCache::new();
        hl.get(&syn, path, &rope, vp.start, vp.end);
        for c in "abc".chars() {
            let at = rope.line_to_char(caret) + 2;
            let span = splice(&mut rope, at, 0, &c.to_string());
            hl.edited(span.0, span.1, span.2);
            let before = hl.highlighted;
            hl.get(&syn, path, &rope, vp.start, vp.end);
            let walked = hl.highlighted - before;
            if c != 'a' {
                assert!(walked <= (vp.end - caret) as u64, "walked {walked} lines for one key");
            }
        }
        // Background work still converges on the exact result.
        while hl.work(&syn, path, &rope, Duration::from_secs(5)) {}
        let n = rope.len_lines();
        assert_eq!(hl.get(&syn, path, &rope, vp.start, vp.end), HlCache::new().get(&syn, path, &rope, vp.start, vp.end));
        assert_eq!(hl.get(&syn, path, &rope, n - 40, n), HlCache::new().get(&syn, path, &rope, n - 40, n));
    }

    /// Highlight `rope` completely, the way background work leaves an open file.
    fn settled(syn: &Syntax, path: &Path, rope: &Rope) -> HlCache {
        let mut hl = HlCache::new();
        while hl.work(syn, path, rope, Duration::from_secs(5)) {}
        hl
    }

    /// Lines background work parses before every line is exact again.
    fn settle(hl: &mut HlCache, syn: &Syntax, path: &Path, rope: &Rope) -> u64 {
        let before = hl.highlighted;
        while hl.work(syn, path, rope, Duration::from_secs(5)) {}
        let n = rope.len_lines();
        assert_eq!(hl.get(syn, path, rope, 0, n), HlCache::new().get(syn, path, rope, 0, n), "not exact after work");
        hl.highlighted - before
    }

    #[test]
    fn background_work_stops_where_an_edit_stops_mattering() {
        let syn = syn();
        let path = Path::new("t.rs");
        let mut rope = Rope::from_str(&SRC.repeat(400));
        let n = rope.len_lines();
        let mid = n / 2;
        let mut hl = settled(&syn, path, &rope);

        // Typing on one line: the walk from the edit soon meets a checkpoint
        // whose parser state it matches, and the rest of the file is reused.
        for c in "let y = 2;".chars() {
            let at = rope.line_to_char(mid) + 4;
            let span = splice(&mut rope, at, 0, &c.to_string());
            hl.edited(span.0, span.1, span.2);
            hl.get(&syn, path, &rope, mid - 20, mid + 20);
            let walked = settle(&mut hl, &syn, path, &rope);
            assert!(walked <= 3 * CHUNK as u64, "typing {c:?} cost {walked} lines of background work");
        }

        // Enter moves everything below down a line; checkpoints move with it.
        let at = rope.line_to_char(mid);
        let span = splice(&mut rope, at, 0, "\n");
        hl.edited(span.0, span.1, span.2);
        let walked = settle(&mut hl, &syn, path, &rope);
        assert!(walked <= 3 * CHUNK as u64, "Enter cost {walked} lines");

        // Deleting a few lines moves them up.
        let (at, to) = (rope.line_to_char(mid + 3), rope.line_to_char(mid + 7));
        let span = splice(&mut rope, at, to - at, "");
        hl.edited(span.0, span.1, span.2);
        let walked = settle(&mut hl, &syn, path, &rope);
        assert!(walked <= 3 * CHUNK as u64, "deleting lines cost {walked} lines");

        // An unclosed raw string changes everything below it: no reuse, and
        // the result is still exact (`settle` checks).
        let at = rope.line_to_char(mid);
        let span = splice(&mut rope, at, 0, "r###\"");
        hl.edited(span.0, span.1, span.2);
        let walked = settle(&mut hl, &syn, path, &rope);
        assert!(walked as usize >= rope.len_lines() - mid - CHUNK, "only {walked} lines re-parsed below an open string");
        let span = splice(&mut rope, at, 5, "");
        hl.edited(span.0, span.1, span.2);
        settle(&mut hl, &syn, path, &rope);
    }

    #[test]
    fn reuse_survives_work_interrupted_by_more_edits() {
        // Edits that land while background work is part-way through the
        // previous one: each walk only revives lines from its own kind.
        let syn = syn();
        let path = Path::new("t.rs");
        let mut rope = Rope::from_str(&SRC.repeat(200));
        let mut hl = settled(&syn, path, &rope);
        let n = rope.len_lines();
        for (i, (line, text)) in [(n / 3, "/*"), (n / 2, "x"), (n / 3, "*/"), (n / 4, "\"\n"), (n / 4, "\""), (n / 2 + 5, "\n\n")].into_iter().enumerate() {
            let at = rope.line_to_char(line) + 1;
            let span = splice(&mut rope, at, 0, text);
            hl.edited(span.0, span.1, span.2);
            let mut left = 1 + i;
            hl.work_until(&syn, path, &rope, &mut || {
                left -= 1;
                left == 0
            });
            let vp = line.saturating_sub(10)..line + 30;
            assert_eq!(hl.get(&syn, path, &rope, vp.start, vp.end), HlCache::new().get(&syn, path, &rope, vp.start, vp.end), "edit {i}");
        }
        settle(&mut hl, &syn, path, &rope);
    }
}

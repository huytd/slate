//! Syntax highlighting shared by editors and the review diff view.
//!
//! Editors highlight incrementally: parser state is checkpointed every `CHUNK` lines so an
//! edit only invalidates what follows it, and only the visible lines (plus the walk from the
//! nearest checkpoint) are highlighted each frame. A small per-frame budget keeps extending
//! the checkpoints in the background so far jumps stay exact.

use std::collections::HashMap;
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

    /// One-shot highlight of a whole side of a diff (used by the review view).
    pub fn highlight_lines(&self, path: &str, lines: &[&str]) -> Option<Vec<LineToks>> {
        let syntax = self.find(Path::new(path), lines.first().copied().unwrap_or(""))?;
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

/// Incremental highlighting state for one document.
pub struct HlCache {
    syntax_name: Option<String>,
    resolved: bool,
    checkpoints: Vec<(ParseState, HighlightState)>,
    lines: HashMap<usize, LineToks>,
}

impl HlCache {
    pub fn new() -> Self {
        HlCache { syntax_name: None, resolved: false, checkpoints: vec![], lines: HashMap::new() }
    }

    /// Call after any edit that touched `line` (0-based) or anything after it.
    pub fn invalidate_from(&mut self, line: usize) {
        self.lines.retain(|&l, _| l < line);
        // checkpoint k holds the state at the start of line k*CHUNK; it stays valid if k*CHUNK <= line
        self.checkpoints.truncate(line / CHUNK + 1);
    }

    pub fn reset(&mut self) {
        self.resolved = false;
        self.syntax_name = None;
        self.checkpoints.clear();
        self.lines.clear();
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

    /// Styled runs for lines `a..b` (clamped). Missing entries mean plain text.
    pub fn get(&mut self, syn: &Syntax, path: &Path, rope: &Rope, a: usize, b: usize) -> Vec<Option<LineToks>> {
        let n_lines = rope.len_lines();
        let b = b.min(n_lines);
        if a >= b {
            return vec![];
        }
        let Some(syntax) = self.resolve(syn, path, rope) else { return vec![None; b - a] };
        if (a..b).all(|l| self.lines.contains_key(&l)) {
            return (a..b).map(|l| self.lines.get(&l).cloned()).collect();
        }
        let hl = Highlighter::new(&syn.theme);
        let ss = syn.set();
        if self.checkpoints.is_empty() {
            self.checkpoints.push((ParseState::new(syntax), HighlightState::new(&hl, ScopeStack::new())));
        }
        let k = (a / CHUNK).min(self.checkpoints.len() - 1);
        let (mut start, exact) = if a - k * CHUNK > MAX_WALK { (a.saturating_sub(APPROX_LEAD), false) } else { (k * CHUNK, true) };
        let (mut ps, mut hs) = if exact {
            self.checkpoints[k].clone()
        } else {
            (ParseState::new(syntax), HighlightState::new(&hl, ScopeStack::new()))
        };
        let mut buf = String::new();
        while start < b {
            if exact && start % CHUNK == 0 && start / CHUNK == self.checkpoints.len() {
                self.checkpoints.push((ps.clone(), hs.clone()));
            }
            line_text(rope, start, &mut buf);
            let len = buf.trim_end_matches(['\n', '\r']).len();
            let toks = highlight_one(&buf, len, &mut ps, &mut hs, &hl, ss);
            if start >= a {
                self.lines.insert(start, toks);
            }
            start += 1;
        }
        (a..b).map(|l| self.lines.get(&l).cloned()).collect()
    }

    /// Extend exact checkpoints for up to `budget`. Returns true if more work remains.
    pub fn work(&mut self, syn: &Syntax, path: &Path, rope: &Rope, budget: Duration) -> bool {
        let Some(syntax) = self.resolve(syn, path, rope) else { return !syn.ready() };
        let n_lines = rope.len_lines();
        let hl = Highlighter::new(&syn.theme);
        let ss = syn.set();
        if self.checkpoints.is_empty() {
            self.checkpoints.push((ParseState::new(syntax), HighlightState::new(&hl, ScopeStack::new())));
        }
        let t0 = Instant::now();
        let mut buf = String::new();
        loop {
            let k = self.checkpoints.len() - 1;
            let from = k * CHUNK;
            if from + CHUNK >= n_lines {
                return false;
            }
            let (mut ps, mut hs) = self.checkpoints[k].clone();
            for l in from..from + CHUNK {
                line_text(rope, l, &mut buf);
                let len = buf.trim_end_matches(['\n', '\r']).len();
                let toks = highlight_one(&buf, len, &mut ps, &mut hs, &hl, ss);
                // Approximate cached lines get replaced by exact ones as we pass them.
                self.lines.insert(l, toks);
            }
            self.checkpoints.push((ps, hs));
            if t0.elapsed() > budget {
                return true;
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

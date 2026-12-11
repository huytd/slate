//! A text document: rope buffer, cursor/selection, grouped undo/redo and editing commands.
//! No UI here, so it is unit-testable.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use ropey::Rope;

use crate::syntax::HlCache;

#[derive(Clone, Debug)]
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
}

#[derive(Clone, Debug)]
struct Group {
    edits: Vec<Edit>,
    before: (usize, Option<usize>),
    after: (usize, Option<usize>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

pub struct Doc {
    pub path: PathBuf,
    /// Workspace-relative path (for display and the symbol index).
    pub rel: String,
    pub rope: Rope,
    /// Bumped on every change.
    pub version: u64,
    pub saved_version: u64,
    /// Contents as of open/last save, to detect edits that revert to the original.
    saved_text: String,
    /// Cached `dirty()` result, cleared on every edit. Computed lazily so the
    /// O(n) comparison only runs once per editing cycle.
    dirty_cache: Cell<Option<bool>>,
    pub disk_mtime: Option<SystemTime>,
    pub crlf: bool,
    /// Cursor as a char index; `anchor` is the other end of the selection.
    pub cursor: usize,
    pub anchor: Option<usize>,
    /// Remembered x (pixels) for vertical movement.
    pub want_x: Option<f32>,
    undo: Vec<Group>,
    redo: Vec<Group>,
    open_group: Option<(Group, EditKind, Instant)>,
    pub hl: HlCache,
    /// First line whose highlighting/outline is stale after the last edit.
    pub dirty_from: Option<usize>,
    /// Requests from commands for the view: scroll so the cursor is visible.
    pub reveal: Option<Reveal>,
    pub flash: Option<(usize, Instant)>,
    pub read_only: bool,
    pub message: Option<String>,
    /// The char after the cursor was auto-inserted as a closing pair.
    auto_pair_pending: bool,
    pub scroll_y: f32,
    pub scroll_x: f32,
    pub find: Option<FindBar>,
    /// Longest line in chars, cached per version (for horizontal scroll range).
    longest: (u64, usize),
    /// Bracket nesting depth at the start of each line, cached per version.
    pub brackets: (u64, Vec<u16>),
    /// Symbols of this buffer, cached per version (outline, breadcrumbs).
    pub syms: (u64, std::sync::Arc<Vec<crate::symbols::Symbol>>),
}

#[derive(Default)]
pub struct FindBar {
    pub query: String,
    pub replace: String,
    pub case: bool,
    pub show_replace: bool,
    pub matches: Vec<(usize, usize)>,
    pub key: (u64, String, bool),
    pub current: usize,
    pub focus_query: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reveal {
    /// Keep the cursor on screen with a small margin.
    Minimal,
    /// Put the cursor line about a third of the way down (used for jumps).
    Center,
}

const MAX_OPEN_BYTES: u64 = 50_000_000;

impl Doc {
    pub fn empty(path: PathBuf, rel: String) -> Doc {
        Doc {
            path,
            rel,
            rope: Rope::new(),
            version: 0,
            saved_version: 0,
            saved_text: String::new(),
            dirty_cache: Cell::new(None),
            disk_mtime: None,
            crlf: false,
            cursor: 0,
            anchor: None,
            want_x: None,
            undo: vec![],
            redo: vec![],
            open_group: None,
            hl: HlCache::new(),
            dirty_from: None,
            reveal: None,
            flash: None,
            read_only: false,
            message: None,
            auto_pair_pending: false,
            scroll_y: 0.0,
            scroll_x: 0.0,
            find: None,
            longest: (u64::MAX, 0),
            brackets: (u64::MAX, vec![]),
            syms: (u64::MAX, std::sync::Arc::new(vec![])),
        }
    }

    pub fn open(path: &Path, rel: String) -> Doc {
        let mut d = Doc::empty(path.to_path_buf(), rel);
        match fs::metadata(path) {
            Ok(m) if m.len() > MAX_OPEN_BYTES => {
                d.read_only = true;
                d.message = Some(format!("File is {} MB — too large to open", m.len() / 1_000_000));
            }
            Ok(m) => {
                d.disk_mtime = m.modified().ok();
                match fs::read(path) {
                    Ok(bytes) => {
                        if bytes[..bytes.len().min(8000)].contains(&0) {
                            d.read_only = true;
                            d.message = Some("Binary file".into());
                        } else {
                            let text = String::from_utf8_lossy(&bytes);
                            d.crlf = text.contains("\r\n");
                            let text = if d.crlf { text.replace("\r\n", "\n") } else { text.into_owned() };
                            d.rope = Rope::from_str(&text);
                            d.saved_text = text;
                        }
                    }
                    Err(e) => d.message = Some(format!("Couldn't read: {e}")),
                }
            }
            Err(_) => {} // new file
        }
        d
    }

    pub fn dirty(&self) -> bool {
        if self.version == self.saved_version {
            return false;
        }
        if let Some(c) = self.dirty_cache.get() {
            return c;
        }
        let c = self.rope.to_string() != self.saved_text;
        self.dirty_cache.set(Some(c));
        c
    }

    pub fn save(&mut self) -> Result<(), String> {
        if self.read_only {
            return Err("read-only".into());
        }
        self.close_group();
        let buffer = self.rope.to_string();
        let mut text = buffer.clone();
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        if let Some(dir) = self.path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        // Write to a temp file then rename, so a crash never leaves a half-written file.
        let tmp = self.path.with_extension(format!(
            "{}.slate-tmp",
            self.path.extension().and_then(|e| e.to_str()).unwrap_or("")
        ));
        let perms = fs::metadata(&self.path).ok().map(|m| m.permissions());
        fs::write(&tmp, text.as_bytes()).map_err(|e| e.to_string())?;
        if let Some(p) = perms {
            let _ = fs::set_permissions(&tmp, p);
        }
        fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
        self.saved_version = self.version;
        self.saved_text = buffer;
        self.dirty_cache.set(None);
        self.disk_mtime = fs::metadata(&self.path).ok().and_then(|m| m.modified().ok());
        Ok(())
    }

    /// Reload from disk if it changed there and we have no unsaved edits. Returns true if reloaded.
    pub fn check_disk(&mut self) -> bool {
        let Ok(m) = fs::metadata(&self.path) else { return false };
        let mtime = m.modified().ok();
        if mtime == self.disk_mtime || self.dirty() || self.read_only {
            if mtime != self.disk_mtime && self.dirty() {
                self.message = Some("Changed on disk — save to overwrite, or close without saving to reload".into());
            }
            return false;
        }
        let cur_line = self.rope.char_to_line(self.cursor.min(self.rope.len_chars()));
        let fresh = Doc::open(&self.path, self.rel.clone());
        if fresh.message.is_some() {
            return false;
        }
        let new = fresh.rope.to_string();
        // Record as an undoable replacement so an external reformat can be undone.
        let len = self.rope.len_chars();
        self.close_group();
        self.replace(0, len, &new, EditKind::Other);
        self.close_group();
        self.saved_version = self.version;
        self.saved_text = new;
        self.dirty_cache.set(None);
        self.disk_mtime = mtime;
        let line = cur_line.min(self.rope.len_lines().saturating_sub(1));
        self.cursor = self.rope.line_to_char(line);
        self.anchor = None;
        true
    }

    // ── primitive edit ────────────────────────────────────────────────────────
    fn replace(&mut self, start: usize, end: usize, text: &str, kind: EditKind) {
        if self.read_only {
            return;
        }
        let (start, end) = (start.min(end), end.max(start).min(self.rope.len_chars()));
        let removed = self.rope.slice(start..end).to_string();
        if removed.is_empty() && text.is_empty() {
            return;
        }
        let now = Instant::now();
        let continue_group = matches!(&self.open_group, Some((_, k, t)) if *k == kind && kind != EditKind::Other && now.duration_since(*t).as_millis() < 1200);
        if !continue_group {
            self.close_group();
            self.open_group = Some((
                Group { edits: vec![], before: (self.cursor, self.anchor), after: (self.cursor, self.anchor) },
                kind,
                now,
            ));
        }
        let line = self.rope.char_to_line(start);
        self.rope.remove(start..end);
        self.rope.insert(start, text);
        if let Some((g, _, t)) = &mut self.open_group {
            g.edits.push(Edit { at: start, removed, inserted: text.to_string() });
            *t = now;
        }
        self.redo.clear();
        self.touched(line);
    }

    fn touched(&mut self, line: usize) {
        self.version += 1;
        self.dirty_cache.set(None);
        self.hl.invalidate_from(line);
        self.dirty_from = Some(self.dirty_from.map_or(line, |l| l.min(line)));
    }

    fn close_group(&mut self) {
        if let Some((mut g, _, _)) = self.open_group.take() {
            g.after = (self.cursor, self.anchor);
            if !g.edits.is_empty() {
                self.undo.push(g);
                if self.undo.len() > 2000 {
                    self.undo.remove(0);
                }
            }
        }
    }

    /// Finish the current undo group (e.g. after the cursor moves).
    pub fn seal(&mut self) {
        if let Some((g, _, _)) = &mut self.open_group {
            g.after = (self.cursor, self.anchor);
        }
        self.close_group();
    }

    pub fn undo(&mut self) {
        self.close_group();
        let Some(g) = self.undo.pop() else { return };
        for e in g.edits.iter().rev() {
            let line = self.rope.char_to_line(e.at.min(self.rope.len_chars()));
            self.rope.remove(e.at..e.at + e.inserted.chars().count());
            self.rope.insert(e.at, &e.removed);
            self.touched(line);
        }
        (self.cursor, self.anchor) = g.before;
        self.clamp();
        self.redo.push(g);
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn redo(&mut self) {
        self.close_group();
        let Some(g) = self.redo.pop() else { return };
        for e in &g.edits {
            let line = self.rope.char_to_line(e.at.min(self.rope.len_chars()));
            self.rope.remove(e.at..e.at + e.removed.chars().count());
            self.rope.insert(e.at, &e.inserted);
            self.touched(line);
        }
        (self.cursor, self.anchor) = g.after;
        self.clamp();
        self.undo.push(g);
        self.reveal = Some(Reveal::Minimal);
    }

    fn clamp(&mut self) {
        let n = self.rope.len_chars();
        self.cursor = self.cursor.min(n);
        self.anchor = self.anchor.map(|a| a.min(n));
    }

    // ── selection helpers ─────────────────────────────────────────────────────
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.cursor).then(|| (a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|(a, b)| self.rope.slice(a..b).to_string())
    }

    pub fn set_cursor(&mut self, pos: usize, extend: bool) {
        let pos = pos.min(self.rope.len_chars());
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = pos;
        self.seal();
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn select(&mut self, a: usize, b: usize) {
        let n = self.rope.len_chars();
        self.anchor = Some(a.min(n));
        self.cursor = b.min(n);
        self.seal();
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn line_col(&self) -> (usize, usize) {
        let c = self.cursor.min(self.rope.len_chars());
        let l = self.rope.char_to_line(c);
        (l, c - self.rope.line_to_char(l))
    }

    /// Chars in `line` excluding the trailing newline.
    pub fn line_len(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let s = self.rope.line(line);
        let mut n = s.len_chars();
        if n > 0 && s.char(n - 1) == '\n' {
            n -= 1;
        }
        n
    }

    pub fn line_string(&self, line: usize) -> String {
        if line >= self.rope.len_lines() {
            return String::new();
        }
        let mut s = self.rope.line(line).to_string();
        if s.ends_with('\n') {
            s.pop();
        }
        s
    }

    pub fn goto(&mut self, line: usize, col: usize) {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        let col = col.min(self.line_len(line));
        self.anchor = None;
        self.cursor = self.rope.line_to_char(line) + col;
        self.want_x = None;
        self.seal();
        self.reveal = Some(Reveal::Center);
        self.flash = Some((line, Instant::now()));
    }

    // ── word boundaries ───────────────────────────────────────────────────────
    fn class(c: char) -> u8 {
        if c.is_alphanumeric() || c == '_' {
            2
        } else if c.is_whitespace() {
            0
        } else {
            1
        }
    }

    pub fn word_left(&self, pos: usize) -> usize {
        let mut p = pos;
        while p > 0 && Self::class(self.rope.char(p - 1)) == 0 && self.rope.char(p - 1) != '\n' {
            p -= 1;
        }
        if p > 0 && self.rope.char(p - 1) == '\n' {
            return if p == pos { p - 1 } else { p };
        }
        if p == 0 {
            return 0;
        }
        let k = Self::class(self.rope.char(p - 1));
        while p > 0 && Self::class(self.rope.char(p - 1)) == k && self.rope.char(p - 1) != '\n' {
            p -= 1;
        }
        p
    }

    pub fn word_right(&self, pos: usize) -> usize {
        let n = self.rope.len_chars();
        let mut p = pos;
        if p < n && self.rope.char(p) == '\n' {
            return p + 1;
        }
        while p < n && Self::class(self.rope.char(p)) == 0 && self.rope.char(p) != '\n' {
            p += 1;
        }
        if p >= n || self.rope.char(p) == '\n' {
            return p;
        }
        let k = Self::class(self.rope.char(p));
        while p < n && Self::class(self.rope.char(p)) == k {
            p += 1;
        }
        p
    }

    /// The identifier-ish word around `pos`, as (start, end).
    pub fn word_at(&self, pos: usize) -> Option<(usize, usize)> {
        let n = self.rope.len_chars();
        let is_w = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let mut a = pos.min(n);
        let mut b = a;
        while a > 0 && is_w(self.rope.char(a - 1)) {
            a -= 1;
        }
        while b < n && is_w(self.rope.char(b)) {
            b += 1;
        }
        (a < b).then_some((a, b))
    }

    pub fn word_string_at(&self, pos: usize) -> Option<String> {
        self.word_at(pos).map(|(a, b)| self.rope.slice(a..b).to_string())
    }

    // ── editing commands ──────────────────────────────────────────────────────
    pub fn insert(&mut self, text: &str) {
        let kind = if text.chars().count() == 1 && !text.contains('\n') { EditKind::Typing } else { EditKind::Other };
        // Typing a closing bracket right before the same auto-inserted one just steps over it.
        if kind == EditKind::Typing && self.selection().is_none() {
            let c = text.chars().next().unwrap();
            if matches!(c, ')' | ']' | '}' | '"' | '\'' | '`')
                && self.cursor < self.rope.len_chars()
                && self.rope.char(self.cursor) == c
                && self.auto_pair_pending
            {
                self.auto_pair_pending = false;
                self.cursor += 1;
                self.reveal = Some(Reveal::Minimal);
                return;
            }
        }
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        self.replace(a, b, text, kind);
        self.cursor = a + text.chars().count();
        self.anchor = None;
        self.want_x = None;
        self.reveal = Some(Reveal::Minimal);
        self.auto_pair_pending = false;
    }

    /// Type one character, auto-closing brackets when the next char is blank.
    pub fn type_char(&mut self, c: char) {
        let close = match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            _ => None,
        };
        if let Some(cl) = close {
            if let Some((a, b)) = self.selection() {
                // wrap the selection
                let inner = self.rope.slice(a..b).to_string();
                self.replace(a, b, &format!("{c}{inner}{cl}"), EditKind::Other);
                self.anchor = Some(a + 1);
                self.cursor = b + 1;
                self.reveal = Some(Reveal::Minimal);
                return;
            }
            let next = (self.cursor < self.rope.len_chars()).then(|| self.rope.char(self.cursor));
            if next.is_none_or(|n| n.is_whitespace() || matches!(n, ')' | ']' | '}' | ',' | ';')) {
                self.insert(&format!("{c}{cl}"));
                self.cursor -= 1;
                self.auto_pair_pending = true;
                return;
            }
        }
        self.insert(&c.to_string());
    }

    pub fn newline(&mut self) {
        let (line, col) = self.line_col();
        let text = self.line_string(line);
        let indent: String = text.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let before: String = text.chars().take(col).collect();
        let after: String = text.chars().skip(col).collect();
        let opens = before.trim_end().ends_with(['{', '(', '[', ':']);
        let closes = after.trim_start().starts_with(['}', ')', ']']);
        let unit = self.indent_unit();
        if opens && closes {
            // {|} → {\n    |\n}
            let s = format!("\n{indent}{unit}\n{indent}");
            self.insert(&s);
            self.cursor -= 1 + indent.chars().count();
        } else if opens {
            self.insert(&format!("\n{indent}{unit}"));
        } else {
            self.insert(&format!("\n{indent}"));
        }
        self.seal();
    }

    pub fn indent_unit(&self) -> String {
        // Detect tabs vs spaces from the first indented lines.
        for l in self.rope.lines().take(400) {
            match l.chars().next() {
                Some('\t') => return "\t".into(),
                Some(' ') => {
                    let n = l.chars().take_while(|c| *c == ' ').count();
                    if n == 2 || n == 4 || n == 8 {
                        return " ".repeat(n.min(4));
                    }
                }
                _ => {}
            }
        }
        "    ".into()
    }

    pub fn backspace(&mut self, word: bool) {
        if let Some((a, b)) = self.selection() {
            self.replace(a, b, "", EditKind::Deleting);
            self.cursor = a;
            self.anchor = None;
        } else if self.cursor > 0 {
            let mut a = if word { self.word_left(self.cursor) } else { self.cursor - 1 };
            if !word {
                // Delete a whole indent unit when only spaces precede the cursor.
                let (line, col) = self.line_col();
                let pre: String = self.line_string(line).chars().take(col).collect();
                if col > 0 && pre.chars().all(|c| c == ' ') {
                    let unit = self.indent_unit().len().max(1);
                    let k = ((col - 1) % unit) + 1;
                    a = self.cursor - k;
                }
                // Remove an empty auto-pair: (|) → |
                let pairs = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];
                if self.cursor < self.rope.len_chars()
                    && pairs.contains(&(self.rope.char(self.cursor - 1), self.rope.char(self.cursor)))
                {
                    self.replace(self.cursor - 1, self.cursor + 1, "", EditKind::Deleting);
                    self.cursor -= 1;
                    self.reveal = Some(Reveal::Minimal);
                    return;
                }
            }
            self.replace(a, self.cursor, "", EditKind::Deleting);
            self.cursor = a;
        }
        self.want_x = None;
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn delete_forward(&mut self, word: bool) {
        if let Some((a, b)) = self.selection() {
            self.replace(a, b, "", EditKind::Deleting);
            self.cursor = a;
            self.anchor = None;
        } else if self.cursor < self.rope.len_chars() {
            let b = if word { self.word_right(self.cursor) } else { self.cursor + 1 };
            self.replace(self.cursor, b, "", EditKind::Deleting);
        }
        self.reveal = Some(Reveal::Minimal);
    }

    /// Range of whole lines touched by the selection (or the cursor line).
    fn line_span(&self) -> (usize, usize) {
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        let la = self.rope.char_to_line(a);
        let mut lb = self.rope.char_to_line(b);
        if lb > la && b == self.rope.line_to_char(lb) {
            lb -= 1; // selection ending at column 0 doesn't include that line
        }
        (la, lb)
    }

    pub fn indent(&mut self, outdent: bool) {
        let unit = self.indent_unit();
        if self.selection().is_none() && !outdent {
            // plain Tab: insert to the next indent stop
            let (_, col) = self.line_col();
            let s = if unit == "\t" { "\t".to_string() } else { " ".repeat(unit.len() - col % unit.len()) };
            self.insert(&s);
            return;
        }
        let (la, lb) = self.line_span();
        self.close_group();
        let (cur_line, _) = self.line_col();
        let mut shift_cursor: isize = 0;
        let mut shift_anchor: isize = 0;
        let anchor_line = self.anchor.map(|a| self.rope.char_to_line(a));
        for l in la..=lb {
            let start = self.rope.line_to_char(l);
            let delta: isize = if outdent {
                let text = self.line_string(l);
                let n = if text.starts_with('\t') { 1 } else { text.chars().take(unit.len()).take_while(|c| *c == ' ').count() };
                if n == 0 {
                    continue;
                }
                self.replace(start, start + n, "", EditKind::Other);
                -(n as isize)
            } else {
                if self.line_len(l) == 0 {
                    continue;
                }
                self.replace(start, start, &unit, EditKind::Other);
                unit.chars().count() as isize
            };
            if l == cur_line {
                shift_cursor = delta;
            }
            if Some(l) == anchor_line {
                shift_anchor = delta;
            }
        }
        self.cursor = (self.cursor as isize + shift_cursor).max(0) as usize;
        self.anchor = self.anchor.map(|a| (a as isize + shift_anchor).max(0) as usize);
        self.clamp();
        self.close_group();
    }

    /// Indent whole lines even with no selection (Cmd+]).
    pub fn indent_lines(&mut self) {
        if self.selection().is_some() {
            self.indent(false);
            return;
        }
        let (l, col) = self.line_col();
        if self.line_len(l) == 0 {
            return;
        }
        let unit = self.indent_unit();
        let start = self.rope.line_to_char(l);
        self.replace_range(start, start, &unit);
        self.cursor = start + col + unit.chars().count();
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn toggle_comment(&mut self, prefix: &str) {
        let (la, lb) = self.line_span();
        let lines: Vec<String> = (la..=lb).map(|l| self.line_string(l)).collect();
        let non_blank: Vec<&String> = lines.iter().filter(|s| !s.trim().is_empty()).collect();
        if non_blank.is_empty() {
            return;
        }
        let all_commented = non_blank.iter().all(|s| s.trim_start().starts_with(prefix));
        let min_indent = non_blank.iter().map(|s| s.chars().take_while(|c| c.is_whitespace()).count()).min().unwrap_or(0);
        self.close_group();
        for (i, text) in lines.iter().enumerate() {
            if text.trim().is_empty() {
                continue;
            }
            let start = self.rope.line_to_char(la + i);
            if all_commented {
                let ws = text.chars().take_while(|c| c.is_whitespace()).count();
                let after: String = text.chars().skip(ws + prefix.chars().count()).take(1).collect();
                let n = prefix.chars().count() + usize::from(after == " ");
                self.replace(start + ws, start + ws + n, "", EditKind::Other);
            } else {
                self.replace(start + min_indent, start + min_indent, &format!("{prefix} "), EditKind::Other);
            }
        }
        self.close_group();
        let end = self.rope.line_to_char(lb) + self.line_len(lb);
        if self.selection().is_some() {
            self.anchor = Some(self.rope.line_to_char(la));
            self.cursor = end;
        } else {
            self.cursor = self.cursor.min(end);
        }
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn delete_line(&mut self) {
        let (la, lb) = self.line_span();
        let a = self.rope.line_to_char(la);
        let b = if lb + 1 < self.rope.len_lines() { self.rope.line_to_char(lb + 1) } else { self.rope.len_chars() };
        let a2 = if b == self.rope.len_chars() && la > 0 { a - 1 } else { a };
        self.close_group();
        self.replace(a2, b, "", EditKind::Other);
        self.close_group();
        let line = la.min(self.rope.len_lines().saturating_sub(1));
        self.cursor = self.rope.line_to_char(line);
        self.anchor = None;
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn move_lines(&mut self, up: bool) {
        let (la, lb) = self.line_span();
        let n = self.rope.len_lines();
        if (up && la == 0) || (!up && lb + 1 >= n) {
            return;
        }
        // Treat the rope as lines; swap the block with its neighbour.
        let get = |d: &Doc, l: usize| d.line_string(l);
        let block: Vec<String> = (la..=lb).map(|l| get(self, l)).collect();
        let other_line = if up { la - 1 } else { lb + 1 };
        let other = get(self, other_line);
        let (first, last) = if up { (la - 1, lb) } else { (la, lb + 1) };
        let a = self.rope.line_to_char(first);
        let b = self.rope.line_to_char(last) + self.line_len(last);
        let mut parts: Vec<String> = block.clone();
        if up {
            parts.push(other);
        } else {
            parts.insert(0, other);
        }
        let new = parts.join("\n");
        let (cur_l, cur_c) = self.line_col();
        let anchor_lc = self.anchor.map(|x| {
            let l = self.rope.char_to_line(x);
            (l, x - self.rope.line_to_char(l))
        });
        self.close_group();
        self.replace(a, b, &new, EditKind::Other);
        self.close_group();
        let shift = |l: usize| if up { l - 1 } else { l + 1 };
        self.cursor = self.rope.line_to_char(shift(cur_l)) + cur_c;
        self.anchor = anchor_lc.map(|(l, c)| self.rope.line_to_char(shift(l)) + c);
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn duplicate_line(&mut self) {
        let (la, lb) = self.line_span();
        let text: Vec<String> = (la..=lb).map(|l| self.line_string(l)).collect();
        let end = self.rope.line_to_char(lb) + self.line_len(lb);
        let s = format!("\n{}", text.join("\n"));
        self.close_group();
        self.replace(end, end, &s, EditKind::Other);
        self.close_group();
        let shift = s.chars().count();
        self.cursor += shift;
        self.anchor = self.anchor.map(|a| a + shift);
        self.reveal = Some(Reveal::Minimal);
    }

    pub fn select_line(&mut self) {
        let (la, lb) = self.line_span();
        let a = self.rope.line_to_char(la);
        let b = if lb + 1 < self.rope.len_lines() { self.rope.line_to_char(lb + 1) } else { self.rope.len_chars() };
        self.select(a, b);
    }

    pub fn replace_range(&mut self, a: usize, b: usize, text: &str) {
        self.close_group();
        self.replace(a, b, text, EditKind::Other);
        self.close_group();
    }

    /// Replace every occurrence (case-insensitive unless `case`). Returns the count.
    pub fn replace_all(&mut self, needle: &str, with: &str, case: bool) -> usize {
        let hits = find_all(&self.rope, needle, case, usize::MAX);
        if hits.is_empty() {
            return 0;
        }
        self.close_group();
        for &(a, b) in hits.iter().rev() {
            self.replace(a, b, with, EditKind::Other);
        }
        self.close_group();
        self.anchor = None;
        self.clamp();
        hits.len()
    }

    /// Symbols of the current buffer contents (rescanned only when the text changes).
    pub fn symbols(&mut self) -> std::sync::Arc<Vec<crate::symbols::Symbol>> {
        if self.syms.0 != self.version {
            let v = crate::symbols::scan_text(&self.rel, self.rope.lines().map(|l| l.to_string()));
            self.syms = (self.version, std::sync::Arc::new(v));
        }
        self.syms.1.clone()
    }

    /// Bracket depth at the start of each line. Strings and line comments are skipped with a
    /// cheap lexer; it only drives bracket colours, so being occasionally off is harmless.
    pub fn bracket_depths(&mut self, comment: &str) -> &Vec<u16> {
        if self.brackets.0 != self.version {
            let mut v = Vec::with_capacity(self.rope.len_lines());
            let mut depth: i32 = 0;
            let cmt: Vec<char> = comment.chars().collect();
            for line in self.rope.lines() {
                v.push(depth.max(0) as u16);
                let chars: Vec<char> = line.chars().collect();
                let mut i = 0;
                let mut in_str = false;
                while i < chars.len() {
                    let c = chars[i];
                    if in_str {
                        if c == '\\' {
                            i += 1;
                        } else if c == '"' {
                            in_str = false;
                        }
                    } else if c == '"' {
                        in_str = true;
                    } else if !cmt.is_empty() && chars[i..].starts_with(&cmt) {
                        break;
                    } else if matches!(c, '(' | '[' | '{') {
                        depth += 1;
                    } else if matches!(c, ')' | ']' | '}') {
                        depth -= 1;
                    }
                    i += 1;
                }
            }
            self.brackets = (self.version, v);
        }
        &self.brackets.1
    }

    pub fn longest_line(&mut self) -> usize {
        if self.longest.0 != self.version {
            let n = self.rope.lines().map(|l| l.len_chars()).max().unwrap_or(0);
            self.longest = (self.version, n);
        }
        self.longest.1
    }

    pub fn home(&mut self, extend: bool) {
        // Smart home: first non-blank, then column 0.
        let (line, col) = self.line_col();
        let text = self.line_string(line);
        let ind = text.chars().take_while(|c| c.is_whitespace()).count();
        let target = if col == ind { 0 } else { ind };
        self.set_cursor(self.rope.line_to_char(line) + target, extend);
        self.want_x = None;
    }

    pub fn end(&mut self, extend: bool) {
        let (line, _) = self.line_col();
        self.set_cursor(self.rope.line_to_char(line) + self.line_len(line), extend);
        self.want_x = None;
    }
}

/// Case-(in)sensitive literal search across the rope. Returns char ranges.
pub fn find_all(rope: &Rope, needle: &str, case: bool, limit: usize) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return vec![];
    }
    let n: Vec<char> = if case { needle.chars().collect() } else { needle.chars().flat_map(char::to_lowercase).collect() };
    let mut out = vec![];
    for (li, line) in rope.lines().enumerate() {
        let base = rope.line_to_char(li);
        let hay: Vec<char> = line.chars().collect();
        let hay_cmp: Vec<char> = if case { hay.clone() } else { hay.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect() };
        if hay_cmp.len() < n.len() {
            continue;
        }
        let mut i = 0;
        while i + n.len() <= hay_cmp.len() {
            if hay_cmp[i..i + n.len()] == n[..] {
                out.push((base + i, base + i + n.len()));
                if out.len() >= limit {
                    return out;
                }
                i += n.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Doc {
        let mut d = Doc::empty("x.rs".into(), "x.rs".into());
        d.rope = Rope::from_str(s);
        d.saved_text = s.to_string();
        d
    }

    #[test]
    fn typing_groups_and_undo() {
        let mut d = doc("");
        for c in "hello".chars() {
            d.type_char(c);
        }
        d.seal();
        d.insert(" world");
        assert_eq!(d.rope.to_string(), "hello world");
        d.undo();
        assert_eq!(d.rope.to_string(), "hello");
        d.undo();
        assert_eq!(d.rope.to_string(), "");
        d.redo();
        d.redo();
        assert_eq!(d.rope.to_string(), "hello world");
        assert_eq!(d.cursor, 11);
    }

    #[test]
    fn auto_pairs_and_newline_indent() {
        let mut d = doc("");
        d.insert("fn x() ");
        d.type_char('{');
        assert_eq!(d.rope.to_string(), "fn x() {}");
        d.newline();
        assert_eq!(d.rope.to_string(), "fn x() {\n    \n}");
        assert_eq!(d.line_col(), (1, 4));
        d.insert("a(");
        d.type_char(')');
        assert_eq!(d.line_string(1), "    a()");
    }

    #[test]
    fn indent_comment_move_delete() {
        let mut d = doc("a\nb\nc\n");
        d.select(0, 3);
        d.indent(false);
        assert_eq!(d.rope.to_string(), "    a\n    b\nc\n");
        d.indent(true);
        assert_eq!(d.rope.to_string(), "a\nb\nc\n");
        d.toggle_comment("//");
        assert_eq!(d.rope.to_string(), "// a\n// b\nc\n");
        d.toggle_comment("//");
        assert_eq!(d.rope.to_string(), "a\nb\nc\n");
        d.set_cursor(0, false);
        d.move_lines(false);
        assert_eq!(d.rope.to_string(), "b\na\nc\n");
        d.delete_line();
        assert_eq!(d.rope.to_string(), "b\nc\n");
        d.undo();
        assert_eq!(d.rope.to_string(), "b\na\nc\n");
    }

    #[test]
    fn words_and_find() {
        let d = doc("let foo_bar = baz(1);\n");
        assert_eq!(d.word_right(0), 3);
        assert_eq!(d.word_right(3), 11);
        assert_eq!(d.word_left(11), 4);
        assert_eq!(d.word_string_at(6).as_deref(), Some("foo_bar"));
        assert_eq!(find_all(&d.rope, "BA", false, 10), vec![(8, 10), (14, 16)]);
    }

    #[test]
    fn reverting_edits_is_not_dirty() {
        let mut d = doc("hello");
        assert!(!d.dirty());
        for c in " world".chars() {
            d.type_char(c);
        }
        assert!(d.dirty());
        for _ in 0..6 {
            d.backspace(false);
        }
        assert_eq!(d.rope.to_string(), "hello");
        assert!(!d.dirty());
    }

    #[test]
    fn backspace_indent_unit_and_pairs() {
        let mut d = doc("    x\n");
        d.set_cursor(4, false);
        d.backspace(false);
        assert_eq!(d.rope.to_string(), "x\n");
        let mut d = doc("");
        d.type_char('(');
        d.backspace(false);
        assert_eq!(d.rope.to_string(), "");
    }
}

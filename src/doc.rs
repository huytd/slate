//! A text document: rope buffer, cursor/selection, grouped undo/redo and editing commands.
//! No UI here, so it is unit-testable.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use memchr::memmem;
use ropey::{Rope, RopeSlice};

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
    /// Positions of closing brackets that typing an opener inserted and that
    /// are still in the text, kept in step with edits (`splice`). Typing the
    /// same closer right before one of them steps over it instead of adding
    /// a second.
    auto_closers: Vec<usize>,
    pub scroll_y: f32,
    pub scroll_x: f32,
    pub find: Option<FindBar>,
    /// Per-line state kept in step with edits (line lengths, symbols, bracket depths).
    lines: LineCaches,
    /// Symbols of this buffer as last handed out, per version (outline, breadcrumbs).
    pub syms: (u64, std::sync::Arc<Vec<crate::symbols::Symbol>>),
}

/// Per-line state that every edit updates in place (see `Doc::splice`), so the
/// work behind a keystroke is proportional to the edit, not to the file: the
/// outline rescans only edited lines, the longest line comes from cached
/// lengths, and bracket depths are extended lazily up to the visible lines.
#[derive(Default)]
struct LineCaches {
    /// False until first use. Also cleared when the caches fall out of step
    /// (the rope replaced wholesale); they are then rebuilt from scratch.
    ready: bool,
    /// `rope.len_lines()` and `rel` that `lens` and `syms` describe.
    n_lines: usize,
    rel: String,
    /// `len_chars()` of each line, line break included.
    lens: Vec<u32>,
    /// (version, longest line in chars).
    longest: (u64, usize),
    /// Symbols of the buffer, sorted by line.
    syms: Vec<crate::symbols::Symbol>,
    /// Running (unclamped) bracket depth at the start of each line, for a
    /// prefix of the buffer. Extended on demand, cut back at the first edited line.
    depths: Vec<i32>,
    depth_comment: String,
}

impl LineCaches {
    /// Lines `first..=old_last` were replaced by `first..=new_last` (already in `rope`).
    fn edited(&mut self, rope: &Rope, rel: &str, first: usize, old_last: usize, new_last: usize) {
        self.depths.truncate(first + 1);
        if !self.ready {
            return;
        }
        // Out of step (the rope was replaced without going through `splice`): rebuild later.
        if self.n_lines + new_last != rope.len_lines() + old_last {
            self.ready = false;
            return;
        }
        self.lens.splice(first..=old_last, (first..=new_last).map(|l| rope.line(l).len_chars() as u32));
        let lo = self.syms.partition_point(|s| (s.line as usize) < first);
        let hi = self.syms.partition_point(|s| (s.line as usize) <= old_last);
        if new_last != old_last {
            for s in &mut self.syms[hi..] {
                s.line = (s.line as i64 + new_last as i64 - old_last as i64) as u32;
            }
        }
        let fresh = crate::symbols::scan_lines(rel, first as u32, (first..=new_last).map(|l| rope.line(l).to_string()));
        self.syms.splice(lo..hi, fresh);
        self.n_lines = rope.len_lines();
    }
}

/// Change in bracket depth across one line; strings and line comments are skipped.
fn bracket_delta(line: ropey::RopeSlice, comment: &[char]) -> i32 {
    let chars: Vec<char> = line.chars().collect();
    let mut depth = 0;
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
        } else if !comment.is_empty() && chars[i..].starts_with(comment) {
            break;
        } else if matches!(c, '(' | '[' | '{') {
            depth += 1;
        } else if matches!(c, ')' | ']' | '}') {
            depth -= 1;
        }
        i += 1;
    }
    depth
}

/// `rope == s` without materialising the rope as a string.
fn rope_eq(rope: &Rope, s: &str) -> bool {
    if rope.len_bytes() != s.len() {
        return false;
    }
    let mut at = 0;
    for chunk in rope.chunks() {
        if chunk.as_bytes() != &s.as_bytes()[at..at + chunk.len()] {
            return false;
        }
        at += chunk.len();
    }
    true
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
            auto_closers: vec![],
            scroll_y: 0.0,
            scroll_x: 0.0,
            find: None,
            lines: LineCaches { longest: (u64::MAX, 0), ..Default::default() },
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

    /// Give the buffer a new path (Save As on a never-saved tab). Its
    /// language follows the new name: highlighting and symbols start over.
    pub fn rename(&mut self, path: PathBuf, rel: String) {
        self.path = path;
        self.rel = rel;
        self.hl = HlCache::new();
        self.dirty_from = Some(0);
    }

    pub fn dirty(&self) -> bool {
        if self.version == self.saved_version {
            return false;
        }
        if let Some(c) = self.dirty_cache.get() {
            return c;
        }
        let c = !rope_eq(&self.rope, &self.saved_text);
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
        self.splice(start, end - start, text);
        if let Some((g, _, t)) = &mut self.open_group {
            g.edits.push(Edit { at: start, removed, inserted: text.to_string() });
            *t = now;
        }
        self.redo.clear();
    }

    /// The only place the text changes: replace `remove` chars at `at` with
    /// `insert`, then bring the per-line caches up to date for just those lines.
    fn splice(&mut self, at: usize, remove: usize, insert: &str) {
        if !self.auto_closers.is_empty() {
            let n = insert.chars().count();
            self.auto_closers.retain_mut(|p| {
                if *p >= at + remove {
                    *p = *p - remove + n;
                    true
                } else {
                    *p < at
                }
            });
        }
        let line = self.rope.char_to_line(at);
        if !self.lines.ready && self.hl.is_unused() {
            // Nothing cached yet: the next query rebuilds from scratch anyway.
            self.rope.remove(at..at + remove);
            self.rope.insert(at, insert);
            self.touched(line);
            return;
        }
        // Start a line early: a "\r" before `at` can pair with a "\n" at `at`.
        let first = self.rope.char_to_line(at.saturating_sub(1));
        let old_last = self.rope.char_to_line(at + remove);
        self.rope.remove(at..at + remove);
        self.rope.insert(at, insert);
        let new_last = self.rope.char_to_line(at + insert.chars().count());
        if self.lines.ready {
            self.lines.edited(&self.rope, &self.rel, first, old_last, new_last);
        }
        self.hl.edited(first, old_last, new_last);
        self.touched(line);
    }

    /// Make sure the line caches describe the current rope and path; rebuilds
    /// them from scratch if not (first use, or the rope was replaced wholesale).
    /// Returns true if it rebuilt.
    fn sync_lines(&mut self) -> bool {
        let c = &mut self.lines;
        if c.ready && c.n_lines == self.rope.len_lines() && c.rel == self.rel {
            return false;
        }
        c.lens = self.rope.lines().map(|l| l.len_chars() as u32).collect();
        c.syms = crate::symbols::scan_text(&self.rel, self.rope.lines().map(|l| l.to_string()));
        c.depths.clear();
        c.longest = (u64::MAX, 0);
        c.n_lines = self.rope.len_lines();
        c.rel = self.rel.clone();
        c.ready = true;
        true
    }

    fn touched(&mut self, line: usize) {
        self.version += 1;
        self.dirty_cache.set(None);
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
            self.splice(e.at, e.inserted.chars().count(), &e.removed);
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
            self.splice(e.at, e.removed.chars().count(), &e.inserted);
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
                && let Some(i) = self.auto_closers.iter().position(|&p| p == self.cursor)
            {
                self.auto_closers.remove(i);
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
                self.auto_closers.push(self.cursor);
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
        if self.sync_lines() || self.syms.0 != self.version {
            self.syms = (self.version, std::sync::Arc::new(self.lines.syms.clone()));
        }
        self.syms.1.clone()
    }

    /// Bracket depth at the start of lines `a..b` (0 past the end). Strings and line
    /// comments are skipped with a cheap lexer; it only drives bracket colours, so
    /// being occasionally off is harmless. Depths are computed once per line and
    /// kept until an edit above them, so this costs O(lines not yet computed).
    pub fn bracket_depths(&mut self, comment: &str, a: usize, b: usize) -> Vec<u16> {
        self.sync_lines();
        let c = &mut self.lines;
        if c.depth_comment != comment {
            c.depths.clear();
            c.depth_comment = comment.to_string();
        }
        let want = b.min(self.rope.len_lines());
        if c.depths.len() < want {
            let cmt: Vec<char> = comment.chars().collect();
            if c.depths.is_empty() {
                c.depths.push(0);
            }
            // Depth at the start of line k+1 = depth at k + the change across line k.
            let k = c.depths.len() - 1;
            for line in self.rope.lines_at(k).take(want - c.depths.len()) {
                let d = c.depths.last().copied().unwrap_or(0) + bracket_delta(line, &cmt);
                c.depths.push(d);
            }
        }
        (a..b).map(|l| c.depths.get(l).map_or(0, |&d| d.max(0) as u16)).collect()
    }

    pub fn longest_line(&mut self) -> usize {
        if self.sync_lines() || self.lines.longest.0 != self.version {
            let n = self.lines.lens.iter().copied().max().unwrap_or(0) as usize;
            self.lines.longest = (self.version, n);
        }
        self.lines.longest.1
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

/// Case-(in)sensitive literal search across the rope, line by line (a match
/// never spans lines). Returns non-overlapping char ranges, at most `limit`.
pub fn find_all(rope: &Rope, needle: &str, case: bool, limit: usize) -> Vec<(usize, usize)> {
    find_all_in_blocks(rope.slice(..), needle, case, limit, 1 << 16)
}

/// The find bar's matches (at most `limit`) and the index of the first one at
/// or after char `from`. If the list from the top of the file is cut off
/// before `from`, it starts at `from`'s line instead, so the next match after
/// the caret is always in it when there is one.
pub fn find_matches(rope: &Rope, needle: &str, case: bool, from: usize, limit: usize) -> (Vec<(usize, usize)>, usize) {
    let mut hits = find_all(rope, needle, case, limit);
    let mut next = hits.iter().position(|&(a, _)| a >= from);
    if next.is_none() && hits.len() == limit {
        let start = rope.line_to_char(rope.char_to_line(from.min(rope.len_chars())));
        hits = find_all_in_blocks(rope.slice(start..), needle, case, limit, 1 << 16);
        hits.iter_mut().for_each(|h| *h = (h.0 + start, h.1 + start));
        next = hits.iter().position(|&(a, _)| a >= from);
    }
    (hits, next.unwrap_or(0))
}

/// Line breaks as ropey counts them.
fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// `find_all`, searching the text in blocks of about `block` bytes. A needle
/// without line breaks cannot match across lines, so the whole text can be
/// searched as bytes: exact for a case-sensitive search, and for an ASCII
/// needle searched case-insensitively, except where the text has one of the
/// two non-ASCII chars whose lowercase is an ASCII letter (K KELVIN SIGN → k,
/// İ → i). Everything else goes line by line (`find_by_line`).
fn find_all_in_blocks(rope: RopeSlice, needle: &str, case: bool, limit: usize, block: usize) -> Vec<(usize, usize)> {
    if needle.is_empty() || limit == 0 {
        return vec![];
    }
    if needle.chars().any(is_line_break) || (!case && !needle.is_ascii()) {
        return find_by_line(rope, needle, case, limit);
    }
    let pat: Vec<u8> = if case { needle.as_bytes().to_vec() } else { needle.bytes().map(|b| b.to_ascii_lowercase()).collect() };
    let risky = !case && pat.iter().any(|&b| b == b'k' || b == b'i');
    let (finder, pat_chars) = (memmem::Finder::new(&pat), needle.chars().count());
    let mut out = vec![];
    let mut chunks = rope.chunks();
    // `buf` holds the text from char `buf_char0` on: the unsearched tail of
    // the last block (shorter than the needle) plus the next block.
    let (mut buf, mut buf_char0) = (Vec::with_capacity(block + pat.len()), 0);
    loop {
        let fresh = buf.len();
        let mut more = true;
        while buf.len() < block.max(fresh + 1) {
            match chunks.next() {
                Some(c) => buf.extend_from_slice(c.as_bytes()),
                None => {
                    more = false;
                    break;
                }
            }
        }
        if risky && ["\u{212A}", "\u{130}"].iter().any(|c| memmem::find(&buf[fresh..], c.as_bytes()).is_some()) {
            return find_by_line(rope, needle, case, limit);
        }
        if !case {
            buf[fresh..].make_ascii_lowercase();
        }
        // Char offset of byte `counted`, advanced as matches are found.
        let (mut at, mut counted, mut chars) = (0, 0, buf_char0);
        while let Some(i) = finder.find(&buf[at..]) {
            let b = at + i;
            chars += count_chars(&buf[counted..b]);
            counted = b;
            out.push((chars, chars + pat_chars));
            if out.len() >= limit {
                return out;
            }
            at = b + pat.len();
        }
        if !more {
            return out;
        }
        let keep = at.max(buf.len() - (pat.len() - 1).min(buf.len()));
        buf_char0 = chars + count_chars(&buf[counted..keep]);
        buf.drain(..keep);
    }
}

/// Chars in a run of UTF-8 bytes (the bytes that start one), which adds up
/// correctly even when the run splits a char.
fn count_chars(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| (b as i8) >= -0x40).count()
}

/// `find_all` one line at a time, for needles the block search cannot take.
fn find_by_line(rope: RopeSlice, needle: &str, case: bool, limit: usize) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let lower: Vec<u8> = needle.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let pat: &[u8] = if case { needle.as_bytes() } else { &lower };
    let finder = memmem::Finder::new(pat);
    let pat_chars = needle.chars().count();
    let folded: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    let (mut joined, mut hay_lower) = (String::new(), Vec::new());
    let mut base = 0;
    for line in rope.lines() {
        let n_chars = line.len_chars();
        let text = match line.as_str() {
            Some(s) => s,
            None => {
                joined.clear();
                line.chunks().for_each(|c| joined.push_str(c));
                &joined
            }
        };
        let ascii = text.len() == n_chars;
        if case || (ascii && needle.is_ascii()) {
            let hay = if case {
                text.as_bytes()
            } else {
                hay_lower.clear();
                hay_lower.extend(text.bytes().map(|b| b.to_ascii_lowercase()));
                &hay_lower[..]
            };
            let (mut at, mut counted, mut chars) = (0, 0, 0);
            while let Some(i) = finder.find(&hay[at..]) {
                let b = at + i;
                chars += count_chars(&hay[counted..b]);
                counted = b;
                out.push((base + chars, base + chars + pat_chars));
                if out.len() >= limit {
                    return out;
                }
                at = b + pat.len();
            }
        } else if find_in_line_folded(text, &folded, base, limit, &mut out) {
            return out;
        }
        base += n_chars;
    }
    out
}

/// Case-insensitive search of one line for `needle` (already lowercased),
/// comparing each haystack char's first lowercase char. Appends to `out`;
/// true once it holds `limit` matches.
fn find_in_line_folded(line: &str, needle: &[char], base: usize, limit: usize, out: &mut Vec<(usize, usize)>) -> bool {
    let hay: Vec<char> = line.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()] == needle[..] {
            out.push((base + i, base + i + needle.len()));
            if out.len() >= limit {
                return true;
            }
            i += needle.len();
        } else {
            i += 1;
        }
    }
    false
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

    fn typed(s: &str) -> Doc {
        let mut d = doc("");
        for c in s.chars() {
            if c == '\n' {
                d.newline();
            } else {
                d.type_char(c);
            }
        }
        d
    }

    #[test]
    fn typing_a_closing_bracket_steps_over_the_auto_inserted_one() {
        for s in ["foo(x)", "f'{name}'", "((a, b))", "a[i](j)", "{ x: [1, 2] }", "g(h(1), [2])"] {
            let d = typed(s);
            assert_eq!(d.rope.to_string(), s, "typing {s:?}");
            assert_eq!(d.cursor, s.chars().count(), "caret after typing {s:?}");
        }
        // A closer nobody auto-inserted is typed as is.
        assert_eq!(typed("a)").rope.to_string(), "a)");
        // Once Enter moves the closer to its own line, ")" is a new character.
        assert_eq!(typed("f(\n)").rope.to_string(), "f(\n    )\n)");
    }

    #[test]
    fn undo_forgets_auto_inserted_closers() {
        let mut d = typed("(");
        d.undo();
        assert_eq!(d.rope.to_string(), "");
        for c in "x)".chars() {
            d.type_char(c);
        }
        assert_eq!(d.rope.to_string(), "x)");
    }

    #[test]
    fn renaming_a_buffer_changes_its_language_and_save_target() {
        let dir = std::env::temp_dir().join(format!("slate-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut d = Doc::empty(dir.join("untitled"), "untitled".into());
        for c in "def greet():\n    pass\n".chars() {
            d.type_char(c);
        }
        assert!(d.symbols().is_empty(), "no language before it has a name");
        d.rename(dir.join("notes/hello.py"), "notes/hello.py".into());
        let names: Vec<String> = d.symbols().iter().map(|s| s.name.to_string()).collect();
        assert_eq!(names, ["greet"]);
        d.save().unwrap();
        assert_eq!(fs::read_to_string(dir.join("notes/hello.py")).unwrap(), "def greet():\n    pass\n");
        assert!(!dir.join("untitled").exists());
        assert!(!d.dirty());
        let _ = fs::remove_dir_all(&dir);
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

    /// `find_all` as it was before the byte search: the reference semantics.
    fn find_all_reference(rope: &Rope, needle: &str, case: bool, limit: usize) -> Vec<(usize, usize)> {
        if needle.is_empty() {
            return vec![];
        }
        let n: Vec<char> = if case { needle.chars().collect() } else { needle.chars().flat_map(char::to_lowercase).collect() };
        let mut out = vec![];
        for (li, line) in rope.lines().enumerate() {
            let base = rope.line_to_char(li);
            let hay: Vec<char> = line.chars().collect();
            let hay_cmp: Vec<char> = if case { hay.clone() } else { hay.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect() };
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

    #[test]
    fn find_all_matches_the_reference_on_mixed_text() {
        // ASCII and not, case variants that fold oddly (Kelvin sign K → k,
        // İ → i + dot), CRLF, a needle with a newline, lines long enough to
        // span rope chunks, and limits.
        const PIECES: &[&str] = &["self", "Self", "SELF", "x", "aaa", "ab", "\u{212A}ey", "key", "\u{130}d", "id", "é", "É", "日本", "🦀", " ", "\n", "\r\n", "sel", "f"];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for round in 0..60 {
            let pieces = if round % 10 == 0 { 3000 } else { 200 };
            // Odd rounds leave out K and İ, so ASCII needles with k or i take the block search too.
            let text: String = (0..pieces)
                .map(|_| PIECES[next(PIECES.len())])
                .filter(|p| round % 2 == 0 || !p.contains(['\u{212A}', '\u{130}']))
                .collect();
            let rope = Rope::from_str(&text);
            for needle in ["self", "SeLf", "aa", "a", "key", "KEY", "id", "ID", "é", "É", "日本", "🦀x", "f\n", "s", "elf s"] {
                for case in [true, false] {
                    for limit in [usize::MAX, 3] {
                        let want = find_all_reference(&rope, needle, case, limit);
                        // Tiny blocks put block edges inside matches and chars.
                        for block in [1 << 16, 7, 1] {
                            assert_eq!(
                                find_all_in_blocks(rope.slice(..), needle, case, limit, block),
                                want,
                                "round {round}, needle {needle:?}, case {case}, limit {limit}, block {block}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn find_bar_has_the_next_match_after_the_caret_even_when_cut_off() {
        let rope = Rope::from_str(&"x x x\n".repeat(50));
        // The caret on line 40: the first 6 matches are all above it.
        let from = rope.line_to_char(40) + 1;
        let (hits, cur) = find_matches(&rope, "x", true, from, 6);
        assert_eq!(hits.len(), 6);
        assert_eq!(hits[cur], (from + 1, from + 2), "next match after the caret");
        assert!(hits.iter().all(|h| h.0 >= rope.line_to_char(40)));
        // Not cut off: the whole list, from the top.
        let (hits, cur) = find_matches(&rope, "x", true, from, 1000);
        assert_eq!((hits.len(), hits[cur]), (150, (from + 1, from + 2)));
        // Past the last match: wrap to the first.
        assert_eq!(find_matches(&rope, "x", true, rope.len_chars(), 6).1, 0);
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

    // ── per-line caches must match a from-scratch computation after any edit ──

    /// Reference bracket depths: the original whole-buffer algorithm.
    fn oracle_depths(rope: &Rope, comment: &str) -> Vec<u16> {
        let mut v = Vec::with_capacity(rope.len_lines());
        let mut depth: i32 = 0;
        let cmt: Vec<char> = comment.chars().collect();
        for line in rope.lines() {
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
        v
    }

    fn sym_key(s: &crate::symbols::Symbol) -> (String, &'static str, u32, u32, u16) {
        (s.name.to_string(), s.kind.label(), s.line, s.col, s.indent)
    }

    /// Bracket depths for lines `a..b` through the public API.
    fn depths(d: &mut Doc, comment: &str, a: usize, b: usize) -> Vec<u16> {
        d.bracket_depths(comment, a, b)
    }

    fn assert_caches_match(d: &mut Doc, step: &str) {
        let text = d.rope.to_string();
        let want_syms: Vec<_> = crate::symbols::scan_text(&d.rel, d.rope.lines().map(|l| l.to_string()))
            .iter()
            .map(sym_key)
            .collect();
        let got_syms: Vec<_> = d.symbols().iter().map(sym_key).collect();
        assert_eq!(got_syms, want_syms, "symbols after {step}");
        let want_longest = d.rope.lines().map(|l| l.len_chars()).max().unwrap_or(0);
        assert_eq!(d.longest_line(), want_longest, "longest_line after {step}");
        let n = d.rope.len_lines();
        let want = oracle_depths(&d.rope, "//");
        assert_eq!(depths(d, "//", 0, n), want, "bracket depths after {step}");
        // A window in the middle, including lines past the end (reported as 0).
        let (a, b) = (n / 3, n / 3 + 7);
        let want_win: Vec<u16> = (a..b).map(|l| want.get(l).copied().unwrap_or(0)).collect();
        assert_eq!(depths(d, "//", a, b), want_win, "bracket depth window after {step}");
        assert_eq!(d.dirty(), text != d.saved_text, "dirty after {step}");
    }

    /// Tiny deterministic PRNG so the edit scripts are reproducible.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            if n == 0 { 0 } else { (self.next() % n as u64) as usize }
        }
    }

    const SAMPLE: &str = "use std::fmt;\n\npub struct Point { x: i32, y: i32 }\n\nimpl Point {\n    pub fn new(x: i32) -> Self {\n        let s = \"a (string) { with } brackets\";\n        // a comment ( with { brackets\n        Point { x, y: 0 }\n    }\n\n    fn len(&self) -> f64 { 0.0 }\n}\n\nenum Shape { Circle, Square }\n\nfn main() {\n    let p = Point::new(1);\n}\n";
    const SNIPPETS: &[&str] = &[
        "x", "(", ")", "{", "}\n", "\n", "\n\n", "\"", "// ", "fn added() {}\n", "    pub fn method(&self) {\n        call(\n    }\n",
        "struct New;\n", "\r", "\r\n", "\u{2028}", "trait T {\n", "é", "let s = \"(\";\n", "mod m {\n}\n",
    ];

    #[test]
    fn line_caches_match_full_recompute_under_random_edits() {
        for seed in 1..=12u64 {
            let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0x1000_0000_01B3));
            let mut d = doc(SAMPLE);
            assert_caches_match(&mut d, "open");
            for step in 0..160 {
                let len = d.rope.len_chars();
                let op = rng.below(10);
                let what = match op {
                    0..=2 => {
                        let at = rng.below(len + 1);
                        d.set_cursor(at, false);
                        let s = SNIPPETS[rng.below(SNIPPETS.len())];
                        d.insert(s);
                        format!("insert {s:?} at {at}")
                    }
                    3 => {
                        let a = rng.below(len + 1);
                        let b = (a + rng.below(40)).min(len);
                        d.select(a, b);
                        d.backspace(false);
                        format!("delete {a}..{b}")
                    }
                    4 => {
                        let at = rng.below(len + 1);
                        d.set_cursor(at, false);
                        let c = ['a', '(', '}', '\n', '"'][rng.below(5)];
                        d.type_char(c);
                        format!("type {c:?} at {at}")
                    }
                    5 => {
                        d.seal();
                        d.undo();
                        "undo".into()
                    }
                    6 => {
                        d.redo();
                        "redo".into()
                    }
                    7 => {
                        let at = rng.below(len + 1);
                        d.set_cursor(at, false);
                        d.move_lines(rng.below(2) == 0);
                        format!("move line at {at}")
                    }
                    8 => {
                        let a = rng.below(len + 1);
                        let b = (a + rng.below(200)).min(len);
                        d.select(a, b);
                        d.toggle_comment("//");
                        format!("toggle comment {a}..{b}")
                    }
                    _ => {
                        let n = d.replace_all("Point", "Pt", true);
                        format!("replace_all ({n})")
                    }
                };
                assert_caches_match(&mut d, &format!("seed {seed} step {step}: {what}"));
            }
            // Unwind everything, then redo everything.
            while !d.undo.is_empty() {
                d.undo();
            }
            assert_caches_match(&mut d, &format!("seed {seed}: undo all"));
            assert_eq!(d.rope.to_string(), SAMPLE);
            while !d.redo.is_empty() {
                d.redo();
            }
            assert_caches_match(&mut d, &format!("seed {seed}: redo all"));
        }
    }

    #[test]
    fn highlighting_follows_edits_undo_and_redo() {
        use crate::syntax::{BUILTIN_THEME, HlCache, Syntax};
        let syn = Syntax::new(BUILTIN_THEME);
        syn.set();
        let src = "fn f() {\n    let s = 1;\n}\n/* c */\nstruct S;\n".repeat(30);
        let mut d = doc(&src);
        let path = d.path.clone();
        let check = |d: &mut Doc, what: &str| {
            let (n, rope) = (d.rope.len_lines(), d.rope.clone());
            d.hl.get(&syn, &path, &rope, 60, 100);
            while d.hl.work(&syn, &path, &rope, std::time::Duration::from_secs(5)) {}
            let want = HlCache::new().get(&syn, &path, &rope, 0, n);
            assert_eq!(d.hl.get_display(&syn, &path, &rope, 0, n), want, "{what}");
        };
        check(&mut d, "initial");
        // Open a string on line 61 and a block comment on line 70: both
        // change every line below them.
        d.cursor = d.rope.line_to_char(61) + 12;
        for c in "\"oops".chars() {
            d.type_char(c);
        }
        check(&mut d, "after typing a quote");
        d.cursor = d.rope.line_to_char(70);
        d.newline();
        d.type_char('/');
        d.type_char('*');
        check(&mut d, "after Enter and an open comment");
        while !d.undo.is_empty() {
            d.undo();
        }
        check(&mut d, "after undoing everything");
        d.redo();
        check(&mut d, "after one redo");
    }

    #[test]
    fn line_caches_follow_save_and_rename() {
        let mut d = doc(SAMPLE);
        d.set_cursor(0, false);
        d.insert("fn top() {}\n");
        assert_caches_match(&mut d, "insert");
        d.saved_text = d.rope.to_string(); // as after save()
        d.saved_version = d.version;
        assert_caches_match(&mut d, "saved");
        // Same length, different content: still dirty.
        d.select(0, 2);
        d.insert("ab");
        assert_caches_match(&mut d, "same-length edit");
        // Renaming to a file with another language changes what counts as a symbol.
        d.rel = "x.py".into();
        assert_caches_match(&mut d, "rename to .py");
        d.rel = "notes.txt".into();
        assert!(d.symbols().is_empty());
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

//! Turning git output into a full-file diff model: line kinds, numbers, change blocks,
//! word-level spans and syntax styles.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use similar::{Algorithm, DiffTag, capture_diff_slices};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::git::{DIFF_ARGS, FileEntry, GitError, Result, git};
use crate::syntax::{LineToks, Syntax};

const FULL_CONTEXT: &str = "-U1000000000";
const MAX_HIGHLIGHT_LINES: usize = 40_000;
const MAX_INTRALINE_BYTES: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ctx,
    Add,
    Del,
}

#[derive(Clone, Debug)]
pub struct DLine {
    pub kind: Kind,
    /// 0 = not present on that side.
    pub old: u32,
    pub new: u32,
    pub text: String,
}

#[derive(Default)]
pub struct FileDiff {
    pub lines: Vec<DLine>,
    /// Syntax styles per line (None = plain).
    pub styles: Vec<Option<LineToks>>,
    /// Byte ranges of changed words, per line index.
    pub words: HashMap<usize, Vec<(usize, usize)>>,
    /// First / last line index of each contiguous change block.
    pub hunks: Vec<usize>,
    pub hunk_ends: Vec<usize>,
    /// Widest line in terminal cells.
    pub width: usize,
    /// Width of each line-number column.
    pub numw: usize,
    pub message: Option<String>,
}

impl FileDiff {
    pub fn with_message(m: impl Into<String>) -> Self {
        FileDiff { message: Some(m.into()), numw: 4, ..Default::default() }
    }
}

pub fn load(top: &Path, mb: &str, e: &FileEntry, hl: &Syntax) -> FileDiff {
    let mut fd = FileDiff::default();
    if e.binary {
        return FileDiff::with_message("Binary (or very large) file — no text preview");
    }
    if e.untracked() {
        match fs::read(top.join(&e.raw)) {
            Ok(data) => {
                let text = String::from_utf8_lossy(&data);
                let mut body: Vec<&str> = text.split('\n').collect();
                if body.last() == Some(&"") {
                    body.pop();
                }
                fd.lines = body
                    .iter()
                    .enumerate()
                    .map(|(n, t)| DLine { kind: Kind::Add, old: 0, new: n as u32 + 1, text: clean(t) })
                    .collect();
            }
            Err(err) => return FileDiff::with_message(format!("Couldn't read file: {err}")),
        }
    } else {
        let mut args: Vec<std::ffi::OsString> = DIFF_ARGS.iter().map(Into::into).collect();
        args.extend(["--diff-algorithm=histogram".into(), FULL_CONTEXT.into(), mb.into(), "--".into()]);
        if let Some(old) = &e.old_raw {
            args.push(old.clone());
        }
        args.push(e.raw.clone());
        match git(top, &args) {
            Ok(out) => {
                let (lines, binary) = parse_unified(&String::from_utf8_lossy(&out));
                if binary {
                    return FileDiff::with_message("Binary file changed");
                }
                fd.lines = lines;
            }
            Err(err) => return FileDiff::with_message(format!("Couldn't load diff: {err}")),
        }
    }
    if fd.lines.is_empty() {
        return FileDiff::with_message(match e.status {
            'A' | 'U' => "New empty file",
            'D' => "Deleted empty file",
            'R' => "Renamed, content unchanged",
            'T' => "File type changed",
            _ => "Mode change only — no content changes",
        });
    }
    finish(&mut fd, &e.path, hl);
    fd
}

/// A change block from the raw diff: where it lands on the new side, and its base-side text.
struct RawChange {
    /// 1-based line number in the working file where the block's new-side lines begin.
    new_start: usize,
    /// Number of new-side lines (context + additions) inside the block.
    new_count: usize,
    old: Vec<String>,
}

/// Split a unified diff into contiguous change blocks, mirroring how `finish()` derives
/// `FileDiff::hunks` from the parsed lines (same diff args → same block boundaries).
fn raw_changes(out: &str) -> Vec<RawChange> {
    let mut changes = vec![];
    let (mut in_hunk, mut n) = (false, 0u32);
    let mut cur: Option<RawChange> = None;
    let mut in_block = false;
    for raw in out.split('\n') {
        if let Some((_, b)) = parse_hunk_header(raw) {
            (n, in_hunk, in_block) = (b, true, false);
            continue;
        }
        if !in_hunk {
            continue;
        }
        let Some(&c) = raw.as_bytes().first() else { continue };
        match c {
            b' ' => {
                if let Some(ch) = cur.take() {
                    changes.push(ch);
                }
                in_block = false;
                n += 1;
            }
            b'-' => {
                if !in_block {
                    cur = Some(RawChange { new_start: n as usize, new_count: 0, old: vec![] });
                    in_block = true;
                }
                cur.as_mut().unwrap().old.push(raw[1..].to_string());
            }
            b'+' => {
                if !in_block {
                    cur = Some(RawChange { new_start: n as usize, new_count: 0, old: vec![] });
                    in_block = true;
                }
                cur.as_mut().unwrap().new_count += 1;
                n += 1;
            }
            _ => {} // "\ No newline at end of file"
        }
    }
    if let Some(ch) = cur {
        changes.push(ch);
    }
    changes
}

/// Revert one change block (index into `FileDiff::hunks`) back to the base version:
/// the block's new-side lines in the working file are replaced with its base-side lines.
pub fn revert_hunk(top: &Path, mb: &str, e: &FileEntry, k: usize) -> Result<()> {
    let mut args: Vec<std::ffi::OsString> = DIFF_ARGS.iter().map(Into::into).collect();
    args.extend(["--diff-algorithm=histogram".into(), FULL_CONTEXT.into(), mb.into(), "--".into()]);
    args.push(e.raw.clone());
    let out = git(top, &args)?;
    let changes = raw_changes(&String::from_utf8_lossy(&out));
    let Some(ch) = changes.get(k) else {
        return Err(GitError(format!("no such change: {k}")));
    };
    let path = top.join(&e.raw);
    let text = fs::read_to_string(&path).map_err(|err| GitError(format!("couldn't read {}: {err}", e.path)))?;
    let trailing_nl = text.ends_with('\n');
    let mut lines: Vec<&str> = text.split('\n').collect();
    if trailing_nl {
        lines.pop();
    }
    let start = ch.new_start.saturating_sub(1).min(lines.len());
    let end = (start + ch.new_count).min(lines.len());
    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len() - (end - start) + ch.old.len());
    out_lines.extend(lines[..start].iter().map(|s| s.to_string()));
    out_lines.extend(ch.old.iter().cloned());
    out_lines.extend(lines[end..].iter().map(|s| s.to_string()));
    let mut data = out_lines.join("\n");
    if trailing_nl && !out_lines.is_empty() {
        data.push('\n');
    }
    fs::write(&path, data).map_err(|err| GitError(format!("couldn't write {}: {err}", e.path)))?;
    Ok(())
}

/// Expand tabs and make control characters visible so they can't corrupt the terminal.
pub fn clean(t: &str) -> String {
    let t = t.strip_suffix('\r').unwrap_or(t);
    let mut out = String::with_capacity(t.len());
    let mut col = 0usize;
    for ch in t.chars() {
        match ch {
            '\t' => {
                let n = 4 - col % 4;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            c if (c as u32) < 0x20 => {
                out.push(char::from_u32(0x2400 + c as u32).unwrap_or('?'));
                col += 1;
            }
            '\u{7f}' => {
                out.push('\u{2421}');
                col += 1;
            }
            c if ('\u{80}'..='\u{9f}').contains(&c) => {
                out.push('\u{fffd}');
                col += 1;
            }
            c => {
                out.push(c);
                col += c.width().unwrap_or(0);
            }
        }
    }
    out
}

pub fn parse_unified(out: &str) -> (Vec<DLine>, bool) {
    let mut lines = Vec::new();
    let (mut in_hunk, mut binary) = (false, false);
    let (mut o, mut n) = (0u32, 0u32);
    for raw in out.split('\n') {
        if let Some((a, b)) = parse_hunk_header(raw) {
            (o, n, in_hunk) = (a, b, true);
            continue;
        }
        if !in_hunk {
            if raw.starts_with("Binary files") {
                binary = true;
            }
            continue;
        }
        let Some(c) = raw.chars().next() else { continue };
        let text = || clean(&raw[1..]);
        match c {
            ' ' => {
                lines.push(DLine { kind: Kind::Ctx, old: o, new: n, text: text() });
                o += 1;
                n += 1;
            }
            '-' => {
                lines.push(DLine { kind: Kind::Del, old: o, new: 0, text: text() });
                o += 1;
            }
            '+' => {
                lines.push(DLine { kind: Kind::Add, old: 0, new: n, text: text() });
                n += 1;
            }
            _ => {} // "\ No newline at end of file"
        }
    }
    (lines, binary)
}

/// "@@ -a[,b] +c[,d] @@" → (a, c)
fn parse_hunk_header(s: &str) -> Option<(u32, u32)> {
    let rest = s.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let first = |x: &str| x.split(',').next()?.parse().ok();
    Some((first(old)?, first(new)?))
}

fn finish(fd: &mut FileDiff, path: &str, hl: &Syntax) {
    let l = &fd.lines;
    let n = l.len();
    fd.hunks = (0..n).filter(|&k| l[k].kind != Kind::Ctx && (k == 0 || l[k - 1].kind == Kind::Ctx)).collect();
    fd.hunk_ends = (0..n).filter(|&k| l[k].kind != Kind::Ctx && (k + 1 == n || l[k + 1].kind == Kind::Ctx)).collect();
    fd.width = l.iter().map(|x| x.text.width()).max().unwrap_or(0);
    let maxno = l.iter().map(|x| x.old.max(x.new)).max().unwrap_or(0);
    fd.numw = maxno.to_string().len().max(4);
    fd.words = intraline(l);

    fd.styles = vec![None; n];
    if n <= MAX_HIGHLIGHT_LINES {
        let side = |skip: Kind| -> (Vec<usize>, Vec<&str>) {
            let idx: Vec<usize> = (0..n).filter(|&k| l[k].kind != skip).collect();
            let txt = idx.iter().map(|&k| l[k].text.as_str()).collect();
            (idx, txt)
        };
        let (new_idx, new_txt) = side(Kind::Del);
        if let Some(st) = hl.highlight_lines(path, &new_txt) {
            for (k, s) in new_idx.into_iter().zip(st) {
                fd.styles[k] = Some(s);
            }
        }
        if l.iter().any(|x| x.kind == Kind::Del) {
            let (old_idx, old_txt) = side(Kind::Add);
            if let Some(st) = hl.highlight_lines(path, &old_txt) {
                for (k, s) in old_idx.into_iter().zip(st) {
                    if l[k].kind == Kind::Del {
                        fd.styles[k] = Some(s);
                    }
                }
            }
        }
    }
}

/// Split into words, whitespace runs and single punctuation characters (byte ranges).
fn tokens(s: &str) -> Vec<(usize, usize)> {
    #[derive(PartialEq)]
    enum C {
        W,
        S,
        P,
    }
    let class = |c: char| if c.is_alphanumeric() || c == '_' { C::W } else if c.is_whitespace() { C::S } else { C::P };
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut prev: Option<C> = None;
    for (i, c) in s.char_indices() {
        let k = class(c);
        let end = i + c.len_utf8();
        match (&prev, &k) {
            (Some(p), k2) if p == k2 && *k2 != C::P => out.last_mut().unwrap().1 = end,
            _ => out.push((i, end)),
        }
        prev = Some(k);
    }
    out
}

fn intraline(l: &[DLine]) -> HashMap<usize, Vec<(usize, usize)>> {
    let mut words: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    let mut i = 0;
    while i < l.len() {
        if l[i].kind == Kind::Ctx {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < l.len() && l[j].kind != Kind::Ctx {
            j += 1;
        }
        let dels: Vec<usize> = (i..j).filter(|&k| l[k].kind == Kind::Del).collect();
        let adds: Vec<usize> = (i..j).filter(|&k| l[k].kind == Kind::Add).collect();
        for (&a, &b) in dels.iter().zip(&adds) {
            let (s1, s2) = (&l[a].text, &l[b].text);
            if s1.len() > MAX_INTRALINE_BYTES || s2.len() > MAX_INTRALINE_BYTES {
                continue;
            }
            let (r1, r2) = (tokens(s1), tokens(s2));
            let t1: Vec<&str> = r1.iter().map(|&(x, y)| &s1[x..y]).collect();
            let t2: Vec<&str> = r2.iter().map(|&(x, y)| &s2[x..y]).collect();
            if t1.is_empty() || t2.is_empty() {
                continue;
            }
            let ops = capture_diff_slices(Algorithm::Myers, &t1, &t2);
            let same: usize = ops
                .iter()
                .map(|op| op.as_tag_tuple())
                .filter(|(t, ..)| *t == DiffTag::Equal)
                .map(|(_, o, _)| o.len())
                .sum();
            if ((2 * same) as f64) / ((t1.len() + t2.len()) as f64) < 0.4 {
                continue; // too different: whole-line tint is clearer than confetti
            }
            for op in &ops {
                let (tag, o, n) = op.as_tag_tuple();
                if tag == DiffTag::Equal {
                    continue;
                }
                if !o.is_empty() {
                    words.entry(a).or_default().push((r1[o.start].0, r1[o.end - 1].1));
                }
                if !n.is_empty() {
                    words.entry(b).or_default().push((r2[n.start].0, r2[n.end - 1].1));
                }
            }
        }
        i = j;
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_context_diff() {
        let out = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n\\ No newline at end of file\n";
        let (l, bin) = parse_unified(out);
        assert!(!bin);
        let k: Vec<_> = l.iter().map(|x| (x.kind, x.old, x.new, x.text.as_str())).collect();
        assert_eq!(k, vec![(Kind::Ctx, 1, 1, "a"), (Kind::Del, 2, 0, "b"), (Kind::Add, 0, 2, "B"), (Kind::Ctx, 3, 3, "c")]);
    }

    #[test]
    fn word_spans() {
        let mk = |kind, t: &str| DLine { kind, old: 1, new: 1, text: t.into() };
        let l = vec![mk(Kind::Del, "self.speed = 10"), mk(Kind::Add, "self.speed = 25  # tuned")];
        let w = intraline(&l);
        assert_eq!(&l[0].text[w[&0][0].0..w[&0][0].1], "10");
        assert!(l[1].text[w[&1][0].0..].starts_with("25"));
    }

    #[test]
    fn clean_expands_tabs_and_controls() {
        assert_eq!(clean("a\tb\r"), "a   b");
        assert_eq!(clean("\x1b[31m"), "\u{241b}[31m");
    }

    #[test]
    fn splits_raw_change_blocks() {
        let out = "@@ -1,7 +1,7 @@\n a\n-b\n+B\n c\n-d\n+E\n f\n";
        let ch = raw_changes(out);
        assert_eq!(ch.len(), 2);
        assert_eq!((ch[0].new_start, ch[0].new_count), (2, 1));
        assert_eq!(ch[0].old, vec!["b"]);
        assert_eq!((ch[1].new_start, ch[1].new_count), (4, 1));
        assert_eq!(ch[1].old, vec!["d"]);
    }

    #[test]
    fn revert_hunk_only_touches_the_selected_change() {
        let dir = std::env::temp_dir().join(format!("slate-revert-hunk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| {
            let o = std::process::Command::new("git").args(args).current_dir(&dir).output().expect("git failed");
            assert!(o.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&o.stderr));
        };
        g(&["init", "-q"]);
        g(&["config", "user.email", "t@t"]);
        g(&["config", "user.name", "t"]);
        fs::write(dir.join("f.txt"), "a\nb\nc\nx\nd\ne\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "base"]);
        // two uncommitted changes: b→B and d→D
        fs::write(dir.join("f.txt"), "a\nB\nc\nx\nD\ne\n").unwrap();
        let e = crate::git::FileEntry {
            path: "f.txt".into(),
            raw: "f.txt".into(),
            old_path: None,
            old_raw: None,
            status: 'M',
            added: 2,
            deleted: 2,
            binary: false,
        };
        revert_hunk(&dir, "HEAD", &e, 1).unwrap();
        assert_eq!(fs::read_to_string(dir.join("f.txt")).unwrap(), "a\nB\nc\nx\nd\ne\n");
        revert_hunk(&dir, "HEAD", &e, 0).unwrap();
        assert_eq!(fs::read_to_string(dir.join("f.txt")).unwrap(), "a\nb\nc\nx\nd\ne\n");
        let _ = fs::remove_dir_all(&dir);
    }
}

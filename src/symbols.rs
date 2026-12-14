//! Symbol index without an LSP.
//!
//! One `rg` pass over the workspace finds candidate definition lines using the union of every
//! language's patterns (fast, parallel, .gitignore-aware). Each hit is then re-checked in-process
//! against the patterns for that file's language to extract the name and kind. Saved and edited
//! buffers are rescanned in-process with the same table, so the outline is always current.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::{fs, io::Read};

use regex::Regex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Function,
    Method,
    Type,
    Impl,
    Module,
    Constant,
    Variable,
    Macro,
    Heading,
}

impl Kind {
    #[allow(dead_code)]
    pub fn badge(self) -> &'static str {
        match self {
            Kind::Function => "fn",
            Kind::Method => "me",
            Kind::Type => "ty",
            Kind::Impl => "im",
            Kind::Module => "md",
            Kind::Constant => "co",
            Kind::Variable => "va",
            Kind::Macro => "ma",
            Kind::Heading => "#",
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Kind::Function => "function",
            Kind::Method => "method",
            Kind::Type => "type",
            Kind::Impl => "impl",
            Kind::Module => "module",
            Kind::Constant => "constant",
            Kind::Variable => "variable",
            Kind::Macro => "macro",
            Kind::Heading => "heading",
        }
    }

    /// Ranking bonus: definitions people jump to most come first on ties.
    pub fn weight(self) -> u32 {
        match self {
            Kind::Type | Kind::Function => 12,
            Kind::Method | Kind::Module | Kind::Macro | Kind::Impl => 9,
            Kind::Constant | Kind::Heading => 6,
            Kind::Variable => 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: Arc<str>,
    pub kind: Kind,
    /// Workspace-relative path.
    pub path: Arc<str>,
    /// 0-based line and char column.
    pub line: u32,
    pub col: u32,
    /// Indentation depth (in columns) — used to nest the outline.
    pub indent: u16,
}

struct Pat {
    kind: Kind,
    re: Regex,
    /// Indented matches become this kind instead (e.g. fn inside impl → method).
    nested: Option<Kind>,
}

struct Lang {
    exts: &'static [&'static str],
    pats: Vec<Pat>,
    raw: Vec<&'static str>,
}

const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "else", "do", "try", "new", "delete", "sizeof", "case", "match",
    "throw", "await", "yield", "typeof", "function", "using", "goto", "elif", "with", "in", "not", "and", "or", "is",
];

fn langs() -> &'static Vec<Lang> {
    static L: OnceLock<Vec<Lang>> = OnceLock::new();
    L.get_or_init(|| {
        use Kind::*;
        let def = |exts: &'static [&'static str], pats: &[(Kind, &'static str, Option<Kind>)]| Lang {
            exts,
            raw: pats.iter().map(|p| p.1).collect(),
            pats: pats
                .iter()
                .map(|&(kind, re, nested)| Pat { kind, re: Regex::new(re).expect(re), nested })
                .collect(),
        };
        vec![
            def(
                &["rs"],
                &[
                    (Function, r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|default|extern(?:\s+"[^"]*")?)\s+)*fn\s+(?P<name>[A-Za-z_]\w*)"#, Some(Method)),
                    (Type, r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:struct|enum|union|trait|type)\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Impl, r"^\s*(?:unsafe\s+)?impl(?:\s*<[^{]*?>)?\s+(?:[\w:<>, &']+\s+for\s+)?(?P<name>[A-Za-z_][\w:]*)", None),
                    (Module, r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Constant, r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+(?:mut\s+)?(?P<name>[A-Za-z_]\w*)\s*:", None),
                    (Macro, r"^\s*(?:#\[macro_export\]\s*)?macro_rules!\s*(?P<name>[A-Za-z_]\w*)", None),
                    (Variable, r"^\s*let\s+(?:mut\s+)?(?P<name>[A-Za-z_]\w*)", None),
                ],
            ),
            def(
                &["py", "pyi"],
                &[
                    (Function, r"^\s*(?:async\s+)?def\s+(?P<name>[A-Za-z_]\w*)", Some(Method)),
                    (Type, r"^\s*class\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Variable, r"^(?P<name>[A-Za-z_]\w*)\s*(?::[^=]+)?=[^=]", None),
                    (Variable, r"^\s+self\.(?P<name>[A-Za-z_]\w*)\s*(?::[^=]+)?=[^=]", None),
                ],
            ),
            def(
                &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "vue", "svelte"],
                &[
                    (Function, r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s+(?P<name>[A-Za-z_$][\w$]*)", None),
                    (Type, r"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+(?P<name>[A-Za-z_$][\w$]*)", None),
                    (Type, r"^\s*(?:export\s+)?(?:declare\s+)?(?:interface|type|enum)\s+(?P<name>[A-Za-z_$][\w$]*)", None),
                    (Module, r"^\s*(?:export\s+)?(?:declare\s+)?(?:namespace|module)\s+(?P<name>[A-Za-z_$][\w$.]*)", None),
                    (Variable, r"^\s*(?:export\s+)?(?:declare\s+)?(?:const|let|var)\s+(?P<name>[A-Za-z_$][\w$]*)", None),
                    (Method, r"^\s+(?:(?:public|private|protected|static|async|readonly|get|set|override|abstract)\s+)*\*?(?P<name>[A-Za-z_$#][\w$]*)\s*(?:<[^>]*>)?\s*\([^)]*\)?\s*(?::\s*[^{;=]+)?\{\s*$", None),
                ],
            ),
            def(
                &["go"],
                &[
                    (Function, r"^func\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Method, r"^func\s+\([^)]*\)\s*(?P<name>[A-Za-z_]\w*)", None),
                    (Type, r"^\s*type\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Constant, r"^\s*const\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Variable, r"^\s*var\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Variable, r"^\s*(?P<name>[A-Za-z_]\w*)\s*:=", None),
                ],
            ),
            def(
                &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "hxx", "ipp", "m", "mm", "cu", "cuh"],
                &[
                    (Type, r"^\s*(?:typedef\s+)?(?:template\s*<[^>]*>\s*)?(?:struct|class|union|enum(?:\s+class)?)\s+(?:\w+\s+)*?(?P<name>[A-Za-z_]\w*)\s*(?:final\s*)?(?:[:{]|$)", None),
                    (Macro, r"^\s*#\s*define\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Module, r"^\s*namespace\s+(?P<name>[A-Za-z_][\w:]*)", None),
                    (Type, r"^\s*typedef\s+.*?\b(?P<name>[A-Za-z_]\w*)\s*;\s*$", None),
                    (Type, r"^\s*using\s+(?P<name>[A-Za-z_]\w*)\s*=", None),
                    (Function, r"^(?:[A-Za-z_][\w:<>,*&\s]*?[\s*&])?(?P<name>[A-Za-z_~][\w:~]*)\s*\([^;]*$", None),
                ],
            ),
            def(
                &["java", "kt", "kts", "scala", "cs", "swift", "dart", "groovy"],
                &[
                    (Type, r"^\s*(?:(?:public|private|protected|internal|static|final|abstract|sealed|open|data|enum|inner|partial|fileprivate|override|actor|indirect)\s+)*(?:class|interface|enum|record|struct|protocol|object|trait|extension|actor)\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Function, r"^\s*(?:(?:public|private|protected|internal|static|final|override|open|suspend|inline|operator|infix|tailrec|mutating|fileprivate|async|@\w+)\s+)*(?:fun|func|def)\s+(?:<[^>]*>\s*)?(?:[\w.]+\.)?(?P<name>[A-Za-z_]\w*)", Some(Method)),
                    (Method, r"^\s+(?:(?:public|private|protected|internal|static|final|abstract|synchronized|override|virtual|async|sealed|native|extern|unsafe|new)\s+)+[\w<>\[\],.?]+(?:\s*<[^>]*>)?\s+(?P<name>[A-Za-z_]\w*)\s*\(", None),
                    (Variable, r"^\s*(?:(?:public|private|protected|internal|static|final|override|lateinit|const|lazy|weak|fileprivate)\s+)*(?:val|var|let)\s+(?P<name>[A-Za-z_]\w*)", None),
                ],
            ),
            def(
                &["rb", "rake", "gemspec"],
                &[
                    (Function, r"^\s*def\s+(?:self\.)?(?P<name>[A-Za-z_]\w*[?!=]?)", Some(Method)),
                    (Type, r"^\s*class\s+(?P<name>[A-Z][\w:]*)", None),
                    (Module, r"^\s*module\s+(?P<name>[A-Z][\w:]*)", None),
                    (Constant, r"^\s*(?P<name>[A-Z][A-Z0-9_]*)\s*=", None),
                ],
            ),
            def(
                &["php"],
                &[
                    (Function, r"^\s*(?:(?:public|private|protected|static|abstract|final)\s+)*function\s+(?P<name>[A-Za-z_]\w*)", Some(Method)),
                    (Type, r"^\s*(?:(?:abstract|final|readonly)\s+)*(?:class|interface|trait|enum)\s+(?P<name>[A-Za-z_]\w*)", None),
                ],
            ),
            def(
                &["lua"],
                &[
                    (Function, r"^\s*(?:local\s+)?function\s+(?P<name>[A-Za-z_][\w.:]*)", None),
                    (Variable, r"^\s*local\s+(?P<name>[A-Za-z_]\w*)\s*=", None),
                ],
            ),
            def(
                &["zig"],
                &[
                    (Function, r"^\s*(?:pub\s+)?(?:export\s+|extern\s+|inline\s+)?fn\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Constant, r"^\s*(?:pub\s+)?const\s+(?P<name>[A-Za-z_]\w*)", None),
                    (Variable, r"^\s*(?:pub\s+)?var\s+(?P<name>[A-Za-z_]\w*)", None),
                ],
            ),
            def(
                &["ex", "exs"],
                &[
                    (Function, r"^\s*(?:def|defp|defmacro|defmacrop|defguard)\s+(?P<name>[A-Za-z_]\w*[?!]?)", None),
                    (Module, r"^\s*defmodule\s+(?P<name>[\w.]+)", None),
                ],
            ),
            def(
                &["sh", "bash", "zsh", "fish"],
                &[
                    (Function, r"^\s*(?:function\s+)?(?P<name>[A-Za-z_][\w:-]*)\s*\(\)", None),
                    (Function, r"^\s*function\s+(?P<name>[A-Za-z_][\w:-]*)", None),
                ],
            ),
            def(
                &["hs"],
                &[
                    (Function, r"^(?P<name>[a-z_][\w']*)\s*::", None),
                    (Type, r"^\s*(?:data|newtype|type|class)\s+(?:\([^)]*\)\s*=>\s*)?(?P<name>[A-Z][\w']*)", None),
                ],
            ),
            def(
                &["ml", "mli"],
                &[
                    (Function, r"^\s*let\s+(?:rec\s+)?(?P<name>[a-z_][\w']*)", None),
                    (Type, r"^\s*type\s+(?:'\w+\s+)?(?P<name>[a-z_][\w']*)", None),
                    (Module, r"^\s*module\s+(?:type\s+)?(?P<name>[A-Z][\w']*)", None),
                ],
            ),
            def(
                &["clj", "cljs", "cljc", "el", "lisp", "scm", "rkt"],
                &[(Function, r"^\s*\((?:def\w*|define\w*)\s+\(?(?P<name>[^\s()\[\]]+)", None)],
            ),
            def(
                &["md", "markdown", "mdx"],
                &[(Heading, r"^#{1,6}\s+(?P<name>\S.*?)\s*#*\s*$", None)],
            ),
            def(&["toml"], &[(Module, r"^\s*\[\[?(?P<name>[^\]]+)\]\]?", None)]),
            def(&["css", "scss", "less"], &[(Variable, r"^\s*(?P<name>--[\w-]+|\$[\w-]+)\s*:", None)]),
            // (?i:…) not (?i): index_workspace joins all patterns into one alternation, and a bare
            // (?i) would leak into every pattern after this one.
            def(&["sql"], &[(Type, r"(?i:^\s*create\s+(?:or\s+replace\s+)?(?:temp\w*\s+)?(?:table|view|function|procedure|index|type)\s+(?:if\s+not\s+exists\s+)?(?P<name>[\w.]+))", None)]),
            def(&["proto"], &[(Type, r"^\s*(?:message|enum|service)\s+(?P<name>\w+)", None), (Function, r"^\s*rpc\s+(?P<name>\w+)", None)]),
            def(&["tf", "hcl"], &[(Type, r#"^\s*(?:resource|data|module|variable|output)\s+"(?P<name>[^"]+)""#, None)]),
            def(&["nix"], &[(Variable, r"^\s*(?P<name>[A-Za-z_][\w-]*)\s*=", None)]),
            def(&["jl"], &[(Function, r"^\s*function\s+(?P<name>[\w.!]+)", None), (Type, r"^\s*(?:mutable\s+)?struct\s+(?P<name>\w+)", None)]),
            def(&["r", "R"], &[(Function, r"^\s*(?P<name>[\w.]+)\s*(?:<-|=)\s*function", None)]),
        ]
    })
}

fn lang_for(path: &str) -> Option<&'static Lang> {
    let ext = Path::new(path).extension()?.to_str()?;
    // Case-insensitive: macOS and Windows filesystems are, and `.RS`/`.CPP` files exist.
    langs().iter().find(|l| l.exts.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// Parse one `rg --no-heading --line-number --null` record: `path \0 lineno : text`.
fn parse_record(rec: &[u8]) -> Option<(&[u8], u32, &[u8])> {
    let nul = rec.iter().position(|&b| b == 0)?;
    let rest = &rec[nul + 1..];
    let colon = rest.iter().position(|&b| b == b':')?;
    let lineno = std::str::from_utf8(&rest[..colon]).ok()?.parse().ok()?;
    Some((&rec[..nul], lineno, &rest[colon + 1..]))
}

/// The right-hand side of the assignment `name = …`, skipping an optional type
/// annotation between the name and the `=`. `None` for comparisons (`x == y`).
fn assignment_rhs<'a>(line: &'a str, name_end: usize) -> Option<&'a str> {
    let rest = &line[name_end..];
    let eq = rest.find('=')?;
    if !rest[..eq].chars().all(|c| c.is_whitespace() || c.is_alphanumeric() || c == '_' || matches!(c, ':' | '<' | '>' | '[' | ']' | ',' | '|' | '&')) {
        return None;
    }
    if rest[eq + 1..].starts_with('=') {
        return None; // `==`, not `=`
    }
    Some(rest[eq + 1..].trim_start())
}

/// Cut a line at the first comment marker, so trailing comments can't trigger heuristics.
fn before_comment(s: &str) -> &str {
    let mut end = s.len();
    for marker in ["#", "//", "--"] {
        if let Some(i) = s.find(marker) {
            end = end.min(i);
        }
    }
    &s[..end]
}

/// Comment prefix for "toggle comment", by extension.
pub fn line_comment(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "py" | "pyi" | "rb" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yaml" | "yml" | "r" | "R" | "ex" | "exs" | "nix" | "jl"
        | "pl" | "conf" | "cfg" | "ini" | "tf" | "hcl" | "mk" | "cmake" | "dockerfile" => "#",
        "lua" | "sql" | "hs" => "--",
        "clj" | "cljs" | "cljc" | "el" | "lisp" | "scm" | "rkt" => ";;",
        "tex" => "%",
        "vim" => "\"",
        _ => match path.file_name().and_then(|n| n.to_str()).unwrap_or("") {
            "Makefile" | "Dockerfile" | "Justfile" | ".gitignore" | ".env" => "#",
            _ => "//",
        },
    }
}

fn char_col(line: &str, byte: usize) -> u32 {
    line[..byte.min(line.len())].chars().count() as u32
}

/// Extract symbols from one line of a file of the given language.
fn scan_line(lang: &Lang, path: &Arc<str>, lineno: u32, line: &str, out: &mut Vec<Symbol>) {
    if line.len() > 1000 {
        return;
    }
    let before = out.len();
    for p in &lang.pats {
        let Some(c) = p.re.captures(line) else { continue };
        let Some(m) = c.name("name") else { continue };
        let name = m.as_str().trim();
        if name.is_empty() || KEYWORDS.contains(&name) {
            continue;
        }
        if out[before..].iter().any(|s| &*s.name == name) {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let mut kind = p.kind;
        if indent > 0
            && let Some(n) = p.nested {
                kind = n;
            }
        // `const foo = () => …` / `let f = function` are functions in JS/TS. Only trust the
        // closure tokens on the assignment's right-hand side, outside any trailing comment.
        if kind == Kind::Variable
            && assignment_rhs(line, m.end()).is_some_and(|r| {
                let r = before_comment(r);
                r.starts_with("function") || r.starts_with("async") || r.contains("=>")
            })
        {
            kind = Kind::Function;
        }
        out.push(Symbol {
            name: name.into(),
            kind,
            path: path.clone(),
            line: lineno,
            col: char_col(line, m.start()),
            indent: indent.min(u16::MAX as usize) as u16,
        });
    }
}

/// Scan a whole in-memory text (an open buffer) for symbols.
pub fn scan_text(rel_path: &str, text: impl Iterator<Item = String>) -> Vec<Symbol> {
    scan_lines(rel_path, 0, text)
}

/// Scan consecutive lines starting at 0-based line `first`. Each line is scanned
/// independently, so a buffer's symbols can be refreshed one edited range at a time.
pub fn scan_lines(rel_path: &str, first: u32, text: impl Iterator<Item = String>) -> Vec<Symbol> {
    let Some(lang) = lang_for(rel_path) else { return vec![] };
    let path: Arc<str> = rel_path.into();
    let mut out = vec![];
    for (i, line) in text.enumerate() {
        scan_line(lang, &path, first + i as u32, line.trim_end_matches(['\n', '\r']), &mut out);
    }
    out
}

/// Workspace-wide index, keyed by relative path.
#[derive(Default)]
pub struct Index {
    pub by_file: HashMap<Arc<str>, Vec<Symbol>>,
}

/// Generated files (bindings, tables) can hold tens of thousands of "symbols" nobody jumps to.
const MAX_PER_FILE: usize = 4000;

impl Index {
    pub fn iter(&self) -> impl Iterator<Item = &Symbol> {
        self.by_file.values().flatten()
    }

    pub fn len(&self) -> usize {
        self.by_file.values().map(Vec::len).sum()
    }

    pub fn replace_file(&mut self, rel: &str, mut syms: Vec<Symbol>) {
        syms.truncate(MAX_PER_FILE);
        if syms.is_empty() {
            self.by_file.remove(rel);
        } else {
            self.by_file.insert(rel.into(), syms);
        }
    }

    /// Exact-name definitions, best first.
    pub fn definitions(&self, name: &str, from_file: Option<&str>) -> Vec<Symbol> {
        rank(self.iter().filter(|s| &*s.name == name).cloned().collect(), from_file)
    }
}

/// Deduplicate and rank candidate definitions, best first.
///
/// Types and functions come first, then methods/modules/macros, then constants.
/// `impl Foo` blocks are only kept when nothing better matches. Indented
/// locals (`let x` inside a function) only matter in the file we're jumping
/// from, but top-level variables (`export const config = …`, `MAX = 10`) are
/// real cross-file definitions and are kept. Same-file definitions win ties,
/// so a local helper beats an unrelated namesake elsewhere.
pub fn rank(mut v: Vec<Symbol>, from_file: Option<&str>) -> Vec<Symbol> {
    v.sort_by(|a, b| (&*a.path, a.line, a.col).cmp(&(&*b.path, b.line, b.col)));
    v.dedup_by(|a, b| a.path == b.path && a.line == b.line && a.col == b.col && a.name == b.name);
    v.sort_by_key(|s| {
        (
            std::cmp::Reverse(s.kind.weight()),
            from_file.map(|f| &*s.path != f).unwrap_or(true),
            s.path.clone(),
            s.line,
        )
    });
    // `impl Foo` blocks aren't where Foo is defined; keep them only if nothing else matches.
    if v.iter().any(|s| s.kind != Kind::Impl) {
        v.retain(|s| s.kind != Kind::Impl);
    }
    // Indented locals are only useful in the file we're jumping from; a
    // top-level (indent 0) variable is a genuine definition anywhere.
    if v.iter().any(|s| s.kind != Kind::Variable) {
        v.retain(|s| s.kind != Kind::Variable || s.indent == 0 || from_file.is_some_and(|f| &*s.path == f));
    }
    v
}

/// Find `rg`: $SLATE_RG, PATH, then common install locations (GUI apps on macOS get a minimal PATH).
pub fn rg_path() -> PathBuf {
    static P: OnceLock<PathBuf> = OnceLock::new();
    P.get_or_init(|| {
        if let Ok(p) = std::env::var("SLATE_RG") {
            return PathBuf::from(p);
        }
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/run/current-system/sw/bin"].map(PathBuf::from));
        if let Some(h) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(&h).join(".cargo/bin"));
            dirs.push(PathBuf::from(&h).join(".nix-profile/bin"));
        }
        dirs.into_iter().map(|d| d.join("rg")).find(|p| p.is_file()).unwrap_or_else(|| PathBuf::from("rg"))
    })
    .clone()
}

pub fn rg(root: &Path) -> Command {
    let mut c = Command::new(rg_path());
    c.current_dir(root).stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// All files ripgrep would search (respects .gitignore, includes untracked, skips .git).
pub fn list_files(root: &Path) -> Result<Vec<String>, String> {
    let out = rg(root)
        .args(["--files", "--hidden", "--glob", "!.git", "--null"])
        .output()
        .map_err(|e| format!("couldn't run ripgrep ({}): {e}", rg_path().display()))?;
    let mut v: Vec<String> = out
        .stdout
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).trim_start_matches("./").to_string())
        .collect();
    v.sort_by_key(|a| a.to_lowercase());
    Ok(v)
}

/// Build the workspace index with a single ripgrep pass.
pub fn index_workspace(root: &Path) -> Result<Index, String> {
    let mut cmd = rg(root);
    cmd.args(["--no-heading", "--line-number", "--null", "--color", "never", "--no-messages"])
        .args(["--hidden", "--glob", "!.git", "--max-columns", "1000", "--max-filesize", "4M"]);
    for l in langs() {
        for e in l.exts {
            cmd.arg("--glob").arg(format!("*.{e}"));
        }
        for r in &l.raw {
            // rg joins all -e patterns into one regex, so repeated group names would clash.
            cmd.arg("-e").arg(r.replace("(?P<name>", "("));
        }
    }
    let out = cmd.output().map_err(|e| format!("couldn't run ripgrep ({}): {e}", rg_path().display()))?;
    let records: Vec<&[u8]> = out.stdout.split(|&b| b == b'\n').collect();
    // rg groups a file's lines together, so splitting on file boundaries keeps files whole.
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
    let per = records.len().div_ceil(threads).max(1);
    let mut cuts = vec![0usize];
    let path_of = |r: &[u8]| r.iter().position(|&b| b == 0).map(|n| r[..n].to_vec());
    while *cuts.last().unwrap() < records.len() {
        let mut c = (cuts.last().unwrap() + per).min(records.len());
        while c < records.len() && c > 0 && path_of(records[c]) == path_of(records[c - 1]) {
            c += 1;
        }
        cuts.push(c);
    }
    let parts: Vec<HashMap<Arc<str>, Vec<Symbol>>> = std::thread::scope(|sc| {
        let hs: Vec<_> = cuts
            .windows(2)
            .map(|w| {
                let chunk = &records[w[0]..w[1]];
                sc.spawn(move || {
                    let mut m: HashMap<Arc<str>, Vec<Symbol>> = HashMap::new();
                    let mut last: Option<(&[u8], Arc<str>)> = None;
                    for rec in chunk {
                        let Some((p, lineno, text)) = parse_record(rec) else { continue };
                        let path = match &last {
                            Some((lp, a)) if *lp == p => a.clone(),
                            _ => {
                                let a: Arc<str> = String::from_utf8_lossy(p).trim_start_matches("./").into();
                                last = Some((p, a.clone()));
                                a
                            }
                        };
                        let Some(lang) = lang_for(&path) else { continue };
                        let v = m.entry(path.clone()).or_default();
                        if v.len() >= MAX_PER_FILE {
                            continue;
                        }
                        let text = String::from_utf8_lossy(text);
                        scan_line(lang, &path, lineno.saturating_sub(1), text.trim_end_matches('\r'), v);
                    }
                    m
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut idx = Index::default();
    for p in parts {
        idx.by_file.extend(p.into_iter().filter(|(_, v)| !v.is_empty()));
    }
    Ok(idx)
}

/// On-demand definition lookup for a single name.
///
/// The workspace index is built in the background and can lag behind edits or
/// still be running when you jump, so a miss there is not proof that a symbol is
/// undefined. This asks `rg` for every line mentioning `name`, then runs each
/// file's language table over just those lines and keeps real definitions.
pub fn find_definitions(root: &Path, name: &str, from_file: Option<&str>) -> Result<Vec<Symbol>, String> {
    if name.is_empty() {
        return Ok(vec![]);
    }
    let mut cmd = rg(root);
    cmd.args(["--no-heading", "--line-number", "--null", "--color", "never", "--no-messages"])
        .args(["--hidden", "--glob", "!.git", "--max-columns", "1000", "--max-filesize", "4M"])
        .args(["--fixed-strings", "--word-regexp", "--max-count", "2000"]);
    for l in langs() {
        for e in l.exts {
            cmd.arg("--glob").arg(format!("*.{e}"));
        }
    }
    cmd.arg("-e").arg(name);
    let out = cmd.output().map_err(|e| format!("couldn't run ripgrep ({}): {e}", rg_path().display()))?;

    let mut found: Vec<Symbol> = vec![];
    let mut last: Option<(&[u8], Arc<str>)> = None;
    for rec in out.stdout.split(|&b| b == b'\n') {
        let Some((p, lineno, text)) = parse_record(rec) else { continue };
        let path = match &last {
            Some((lp, a)) if *lp == p => a.clone(),
            _ => {
                let a: Arc<str> = String::from_utf8_lossy(p).trim_start_matches("./").into();
                last = Some((p, a.clone()));
                a
            }
        };
        let Some(lang) = lang_for(&path) else { continue };
        let text = String::from_utf8_lossy(text);
        let mut here = vec![];
        scan_line(lang, &path, lineno.saturating_sub(1), text.trim_end_matches('\r'), &mut here);
        found.extend(here.into_iter().filter(|s| &*s.name == name));
        if found.len() >= 500 {
            break;
        }
    }
    Ok(rank(found, from_file))
}

/// One text-search hit from `rg`. Lines with context around a match are
/// included too: those have empty `spans` (a match line always has at least
/// one span), and `col` is 0.
#[derive(Clone, Debug)]
pub struct Hit {
    pub path: Arc<str>,
    pub line: u32,
    pub col: u32,
    pub text: String,
    /// Char ranges of the match within `text`.
    pub spans: Vec<(usize, usize)>,
    /// Index of the context block this line belongs to (per file). Lines of
    /// one match's ±context share a block; the UI separates blocks visually.
    pub block: u32,
}

/// Context lines shown above and below each match.
pub const SEARCH_CONTEXT: u32 = 2;

pub struct SearchOpts {
    pub regex: bool,
    pub case: bool,
    pub word: bool,
}

/// Project-wide text search. Returns (hits, truncated).
pub fn search(root: &Path, query: &str, o: &SearchOpts, limit: usize) -> Result<(Vec<Hit>, bool), String> {
    let mut cmd = rg(root);
    cmd.args(["--json", "--hidden", "--glob", "!.git", "--max-columns", "500", "--max-columns-preview"]);
    if !o.regex {
        cmd.arg("--fixed-strings");
    }
    cmd.arg(if o.case { "--case-sensitive" } else { "--smart-case" });
    if o.word {
        cmd.arg("--word-regexp");
    }
    cmd.arg("-e").arg(query);
    let out = cmd.output().map_err(|e| format!("couldn't run ripgrep: {e}"))?;
    let mut hits = vec![];
    let mut paths: HashMap<String, Arc<str>> = HashMap::new();
    let mut truncated = false;
    for line in out.stdout.split(|&b| b == b'\n') {
        if hits.len() >= limit {
            truncated = true;
            break;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { continue };
        if v["type"] != "match" {
            continue;
        }
        let d = &v["data"];
        let Some(p) = d["path"]["text"].as_str() else { continue };
        let path = paths.entry(p.to_string()).or_insert_with(|| p.trim_start_matches("./").into()).clone();
        let text = d["lines"]["text"].as_str().unwrap_or("").trim_end_matches(['\n', '\r']).to_string();
        let lineno = d["line_number"].as_u64().unwrap_or(1) as u32;
        let to_char = |b: u64| text.get(..b as usize).map(|s| s.chars().count()).unwrap_or(0);
        let spans: Vec<(usize, usize)> = d["submatches"]
            .as_array()
            .map(|a| a.iter().map(|m| (to_char(m["start"].as_u64().unwrap_or(0)), to_char(m["end"].as_u64().unwrap_or(0)))).collect())
            .unwrap_or_default();
        let col = spans.first().map(|s| s.0 as u32).unwrap_or(0);
        // block is assigned by expand_context; placeholder here.
        hits.push(Hit { path, line: lineno - 1, col, text, spans, block: 0 });
    }
    Ok((expand_context(root, hits), truncated))
}

/// Insert SEARCH_CONTEXT lines of context around each match, merging overlapping
/// (or touching) ranges so a line is shown only once. Match lines keep their
/// spans; context lines have none. Files that can't be read fall back to the
/// bare match lines.
fn expand_context(root: &Path, hits: Vec<Hit>) -> Vec<Hit> {
    // Group per file, preserving first-seen order.
    let mut files: Vec<(Arc<str>, Vec<Hit>)> = vec![];
    let mut idx: HashMap<Arc<str>, usize> = HashMap::new();
    for h in hits {
        match idx.get(&h.path) {
            Some(&i) => files[i].1.push(h),
            None => {
                idx.insert(h.path.clone(), files.len());
                files.push((h.path.clone(), vec![h]));
            }
        }
    }
    // ripgrep searches files in parallel, so they arrive in a different order
    // each time; show them sorted by path, so results don't move around.
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = vec![];
    for (path, mut mhs) in files {
        mhs.sort_by_key(|h| h.line);
        let mut blocks: Vec<(u32, u32)> = vec![]; // inclusive ranges
        for h in &mhs {
            let (s, e) = (h.line.saturating_sub(SEARCH_CONTEXT), h.line + SEARCH_CONTEXT);
            match blocks.last_mut() {
                Some(last) if s <= last.1.saturating_add(1) => last.1 = last.1.max(e),
                _ => blocks.push((s, e)),
            }
        }
        let lines: Vec<String> = fs::File::open(root.join(&*path))
            .and_then(|mut f| {
                let mut s = String::new();
                f.read_to_string(&mut s)?;
                Ok(s)
            })
            .map(|s| s.lines().map(|l| l.trim_end().to_string()).collect())
            .unwrap_or_default();
        for (b, (s, e)) in blocks.iter().enumerate() {
            for ln in *s..=*e {
                let matched: Vec<&Hit> = mhs.iter().filter(|h| h.line == ln).collect();
                let text = match lines.get(ln as usize) {
                    Some(t) => t.clone(),
                    None => match matched.first() {
                        Some(h) => h.text.clone(),
                        None => continue,
                    },
                };
                let mut spans: Vec<(usize, usize)> = matched.iter().flat_map(|h| h.spans.iter().cloned()).collect();
                spans.sort();
                let col = matched.iter().map(|h| h.col).min().unwrap_or(0);
                out.push(Hit { path: path.clone(), line: ln, col, text, spans, block: b as u32 });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_results_come_in_path_order() {
        let hit = |p: &str, line: u32| Hit { path: p.into(), line, col: 0, text: format!("{p}:{line}"), spans: vec![(0, 1)], block: 0 };
        // As ripgrep might send them: files interleaved, lines out of order.
        let hits = vec![hit("src/b.rs", 9), hit("README.md", 1), hit("src/a.rs", 4), hit("src/b.rs", 2)];
        let out = expand_context(Path::new("/nonexistent"), hits);
        let got: Vec<String> = out.iter().map(|h| format!("{}:{}", h.path, h.line)).collect();
        assert_eq!(got, ["README.md:1", "src/a.rs:4", "src/b.rs:2", "src/b.rs:9"]);
    }

    fn names(path: &str, src: &str) -> Vec<(String, Kind)> {
        scan_text(path, src.lines().map(str::to_string)).into_iter().map(|s| (s.name.to_string(), s.kind)).collect()
    }

    #[test]
    fn rust() {
        let src = "pub(crate) async fn load(x: u8) {}\nimpl<T: Clone> Display for Engine<T> {\n    pub fn run(&self) {}\n}\npub struct Engine;\nconst MAX: usize = 3;\nmacro_rules! m {}\n    let mut total = 0;\n";
        let n = names("a.rs", src);
        assert!(n.contains(&("load".into(), Kind::Function)));
        assert!(n.contains(&("Engine".into(), Kind::Impl)));
        assert!(n.contains(&("run".into(), Kind::Method)));
        assert!(n.contains(&("Engine".into(), Kind::Type)));
        assert!(n.contains(&("MAX".into(), Kind::Constant)));
        assert!(n.contains(&("m".into(), Kind::Macro)));
        assert!(n.contains(&("total".into(), Kind::Variable)));
    }

    #[test]
    fn python_and_ts() {
        let n = names("a.py", "class Engine:\n    def run(self):\n        self.speed = 3\nMAX = 10\nif x == 1:\n");
        assert_eq!(
            n,
            vec![("Engine".into(), Kind::Type), ("run".into(), Kind::Method), ("speed".into(), Kind::Variable), ("MAX".into(), Kind::Variable)]
        );
        let n = names("a.ts", "export const handler = async (e) => {\nexport interface Props {\n  render(): void {\n  if (x) {\nfunction* gen() {\n");
        assert!(n.contains(&("handler".into(), Kind::Function)));
        assert!(n.contains(&("Props".into(), Kind::Type)));
        assert!(n.contains(&("render".into(), Kind::Method)));
        assert!(n.contains(&("gen".into(), Kind::Function)));
        assert!(!n.iter().any(|(s, _)| s == "if"));
    }

    #[test]
    fn closure_promotion_ignores_comparisons_and_comments() {
        // `=>` in a trailing comment must not turn the assignment into a function.
        let n = names("a.py", "MAX = compute(1)  # returns => lazily\nFLAG = x == y\n");
        assert!(n.contains(&("MAX".into(), Kind::Variable)));
        assert!(n.contains(&("FLAG".into(), Kind::Variable)));
        // …while a real closure still promotes, even with a type annotation.
        let n = names("a.ts", "let cb: Callback = () => {};\n");
        assert!(n.contains(&("cb".into(), Kind::Function)));
        let n = names("a.lua", "-- a => b in a comment\nlocal f = function() end\n");
        assert!(n.contains(&("f".into(), Kind::Function)));
    }

    #[test]
    fn c_and_go() {
        let n = names("a.c", "static int main(int argc, char **argv) {\ntypedef struct node {\n#define MAX 3\n  if (x) {\nint decl(int);\n");
        assert!(n.contains(&("main".into(), Kind::Function)));
        assert!(n.contains(&("node".into(), Kind::Type)));
        assert!(n.contains(&("MAX".into(), Kind::Macro)));
        assert!(!n.iter().any(|(s, _)| s == "if" || s == "decl"));
        let n = names("a.go", "func (s *Server) Serve() error {\nfunc main() {\ntype Server struct {\n\tx := 3\n");
        assert!(n.contains(&("Serve".into(), Kind::Method)));
        assert!(n.contains(&("main".into(), Kind::Function)));
        assert!(n.contains(&("Server".into(), Kind::Type)));
        assert!(n.contains(&("x".into(), Kind::Variable)));
    }

    #[test]
    fn all_patterns_compile_for_ripgrep_too() {
        // rg and the regex crate share a syntax; make sure nothing uses lookaround etc.
        for l in langs() {
            for r in &l.raw {
                Regex::new(r).unwrap();
            }
        }
    }

    #[test]
    fn rank_keeps_top_level_variables_but_drops_locals() {
        let sym = |name: &str, kind: Kind, path: &str, line: u32, indent: u16| Symbol {
            name: name.into(),
            kind,
            path: path.into(),
            line,
            col: 0,
            indent,
        };
        let v = vec![
            sym("config", Kind::Variable, "other.py", 3, 0), // top-level assignment in another file
            sym("config", Kind::Variable, "other.py", 20, 8), // a local with the same name
            sym("config", Kind::Function, "defs.py", 1, 0), // a real function definition
            sym("config", Kind::Variable, "here.py", 9, 4), // a local in the origin file
        ];
        let ranked = rank(v, Some("here.py"));
        let kept: Vec<(&str, u32)> = ranked.iter().map(|s| (&*s.path, s.line)).collect();
        // Function first, then the same-file local, then the cross-file top-level
        // variable; the cross-file local is dropped.
        assert_eq!(kept, vec![("defs.py", 1), ("here.py", 9), ("other.py", 3)]);
    }

    #[test]
    fn on_demand_definitions_find_saved_symbols() {
        if Command::new(rg_path()).arg("--version").output().is_err() {
            return; // ripgrep not installed: index features are unavailable anyway
        }
        let dir = std::env::temp_dir().join(format!("slate-syms-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "pub struct Engine;\npub fn build() {}\n").unwrap();
        std::fs::write(dir.join("b.rs"), "fn use_it() { build(); Engine; missing; }\n").unwrap();
        let defs = find_definitions(&dir, "build", Some("b.rs")).unwrap();
        assert_eq!(defs.len(), 1);
        assert_eq!((&*defs[0].path, defs[0].line, defs[0].kind), ("a.rs", 1, Kind::Function));
        // A name that only ever appears in usage has no definition.
        assert!(find_definitions(&dir, "missing", None).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn global_search_fallback_finds_what_definitions_miss() {
        if Command::new(rg_path()).arg("--version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("slate-global-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // `build` only in usage / substring form, plus a file whose extension
        // has no definition patterns: definition lookup finds nothing, but a
        // default ⌘⇧F search (fixed-string, smart-case, substring) hits both.
        // The Cmd+click fallback runs exactly this search.
        std::fs::write(dir.join("a.rs"), "fn use_it() { build(); rebuild(); }\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "build\n").unwrap();
        assert!(find_definitions(&dir, "build", None).unwrap().is_empty());
        let (hits, truncated) = search(&dir, "build", &SearchOpts { regex: false, case: false, word: false }, 5000).unwrap();
        assert!(!truncated);
        let paths: Vec<&str> = hits.iter().map(|h| &*h.path).collect();
        assert!(paths.contains(&"a.rs"), "global search missed a.rs: {paths:?}");
        assert!(paths.contains(&"notes.txt"), "global search missed notes.txt: {paths:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

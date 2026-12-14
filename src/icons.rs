//! Icons: the Lucide icon font (ISC) for every glyph, file types included (shape by category,
//! tinted with the language's colour); plus font registration (Lucide + the code font) with
//! GPUI's text system.

#![allow(dead_code)] // a few glyphs are kept for future UI

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gpui::{AnyView, App, Div, ElementId, Font, IntoElement, SharedString, Stateful, Window, div, font, prelude::*, px};

use crate::seti;
use crate::symbols::Kind;
use crate::theme::{Col, Theme, hex};

pub const LUCIDE_TTF: &[u8] = include_bytes!("../assets/lucide.ttf");

// Lucide code points (lucide-static font/codepoints.json); comments name the Lucide icon.
pub const FILES: char = '\u{e0cf}'; // files
pub const SEARCH: char = '\u{e151}'; // search
pub const SOURCE_CONTROL: char = '\u{e553}'; // git-compare-arrows
pub const LIST_TREE: char = '\u{e408}'; // list-tree
pub const ACCOUNT: char = '\u{e461}'; // circle-user
pub const GEAR: char = '\u{e29a}'; // sliders-horizontal
pub const CHEVRON_RIGHT: char = '\u{e06f}'; // chevron-right
pub const CHEVRON_DOWN: char = '\u{e06d}'; // chevron-down
pub const CLOSE: char = '\u{e1b2}'; // x
pub const ELLIPSIS: char = '\u{e0b6}'; // ellipsis
pub const ARROW_LEFT: char = '\u{e048}'; // arrow-left
pub const ARROW_RIGHT: char = '\u{e049}'; // arrow-right
pub const ARROW_UP: char = '\u{e04a}'; // arrow-up
pub const ARROW_DOWN: char = '\u{e042}'; // arrow-down
pub const LAYOUT_SIDEBAR_LEFT: char = '\u{e12a}'; // panel-left
pub const LAYOUT_PANEL: char = '\u{e42c}'; // panel-bottom
pub const LAYOUT_SIDEBAR_RIGHT: char = '\u{e432}'; // panel-right-close
pub const LAYOUT_SIDEBAR_RIGHT_OFF: char = '\u{e434}'; // panel-right-open
pub const LAYOUT_PANEL_OFF: char = '\u{e42f}'; // panel-bottom-open
pub const EXPAND_ALL: char = '\u{e211}'; // chevrons-up-down
pub const ROOT_FOLDER: char = '\u{e4c8}'; // folder-root
pub const SPLIT_HORIZONTAL: char = '\u{e098}'; // columns-2
pub const TRASH: char = '\u{e18e}'; // trash-2
pub const ADD: char = '\u{e13d}'; // plus
pub const TERMINAL: char = '\u{e20a}'; // square-terminal
pub const SCREEN_FULL: char = '\u{e112}'; // maximize
pub const BELL: char = '\u{e059}'; // bell
pub const REMOTE: char = '\u{e404}'; // radio-tower
pub const GIT_BRANCH: char = '\u{e0e2}'; // git-branch
pub const CHECK: char = '\u{e06c}'; // check
pub const REFRESH: char = '\u{e149}'; // rotate-cw
pub const GO_TO_FILE: char = '\u{e0cb}'; // file-search
pub const DIFF: char = '\u{e317}'; // file-diff
pub const CASE_SENSITIVE: char = '\u{e3d9}'; // case-sensitive
pub const WHOLE_WORD: char = '\u{e3df}'; // whole-word
pub const REGEX: char = '\u{e1fc}'; // regex
pub const REPLACE_ALL: char = '\u{e3dc}'; // replace-all
pub const COLLAPSE_ALL: char = '\u{e228}'; // chevrons-down-up
pub const CIRCLE_FILLED: char = '\u{e44f}'; // dot
pub const FOLDER: char = '\u{e0d7}'; // folder
pub const FILE: char = '\u{e0c0}'; // file
pub const NEW_FILE: char = '\u{e0c9}'; // file-plus
pub const SPARKLE: char = '\u{e412}'; // sparkles
pub const SYMBOL_METHOD: char = '\u{e22d}'; // square-function
pub const SYMBOL_CLASS: char = '\u{e061}'; // box
pub const SYMBOL_STRUCT: char = '\u{e36a}'; // braces
pub const SYMBOL_VARIABLE: char = '\u{e473}'; // variable
pub const SYMBOL_CONSTANT: char = '\u{e472}'; // pi
pub const SYMBOL_NAMESPACE: char = '\u{e129}'; // package
pub const SYMBOL_INTERFACE: char = '\u{e2ad}'; // component
pub const SYMBOL_KEYWORD: char = '\u{e4a3}'; // key-round
pub const SYMBOL_STRING: char = '\u{e239}'; // quote
pub const MARKDOWN: char = '\u{e384}'; // heading
pub const ERROR: char = '\u{e084}'; // circle-x
pub const WARNING: char = '\u{e193}'; // triangle-alert
pub const EYE: char = '\u{e0ba}'; // eye
pub const MENU: char = '\u{e115}'; // menu
pub const SPLIT_VERTICAL: char = '\u{e439}'; // rows-2
pub const FILE_CODE: char = '\u{e0c3}'; // file-code
pub const FILE_TEXT: char = '\u{e0cc}'; // file-text
pub const FILE_JSON: char = '\u{e36b}'; // file-braces
pub const FILE_CONFIG: char = '\u{e316}'; // file-cog
pub const FILE_TERMINAL: char = '\u{e328}'; // file-terminal
pub const FILE_IMAGE: char = '\u{e31c}'; // file-image
pub const FILE_VIDEO: char = '\u{e32b}'; // file-video-camera
pub const FILE_AUDIO: char = '\u{e55e}'; // file-music
pub const FILE_ARCHIVE: char = '\u{e30d}'; // file-archive
pub const FILE_LOCK: char = '\u{e31e}'; // file-lock
pub const FILE_SHEET: char = '\u{e326}'; // file-spreadsheet
pub const FILE_DB: char = '\u{e81f}'; // file-database
pub const FILE_FONT: char = '\u{e329}'; // file-type
pub const FOLDER_OPEN: char = '\u{e247}'; // folder-open
pub const CHEVRON_LEFT: char = '\u{e06e}'; // chevron-left
pub const PASS: char = '\u{e226}'; // circle-check

static ICON_FAMILY: OnceLock<String> = OnceLock::new();
static MONO_FAMILY: OnceLock<String> = OnceLock::new();
static PROSE_FAMILY: OnceLock<String> = OnceLock::new();

pub fn icon_family() -> SharedString {
    ICON_FAMILY.get().map(|s| SharedString::from(s.clone())).unwrap_or_else(|| "lucide".into())
}

pub fn mono_family() -> SharedString {
    MONO_FAMILY.get().map(|s| SharedString::from(s.clone())).unwrap_or_else(|| "Menlo".into())
}

/// The sans font for rendered markdown: the UI font where it has real bold
/// and italic faces (macOS), else the first installed sans family that does.
/// (GPUI's Linux UI font is IBM Plex Sans; where it is missing, the fallback
/// renders **bold** and _italic_ as regular text.)
pub fn prose_family() -> SharedString {
    PROSE_FAMILY.get().map(|s| SharedString::from(s.clone())).unwrap_or_else(|| UI_FAMILY.into())
}

/// GPUI's name for the platform UI font (SF Pro on macOS).
pub const UI_FAMILY: &str = ".SystemUIFont";

pub fn icon_font() -> Font {
    font(icon_family())
}

pub fn mono_font() -> Font {
    font(mono_family())
}

/// A Lucide glyph, sized and coloured.
pub fn icon_el(glyph: char, size: f32, color: Col) -> Div {
    div()
        .font_family(icon_family())
        .text_size(px(size))
        .text_color(color)
        .flex_none()
        .child(glyph.to_string())
}

/// A square icon button: icon only, hover background, tooltip. The caller wires `on_click`.
pub fn icon_button(id: impl Into<ElementId>, glyph: char, tip: &str, th: &Theme, box_size: f32, glyph_size: f32, on: bool) -> Stateful<Div> {
    let mut d = div()
        .id(id)
        .w(px(box_size))
        .h(px(box_size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .text_color(if on { th.text } else { th.dim })
        .child(icon_el(glyph, glyph_size, if on { th.text } else { th.dim }));
    if on {
        d = d.bg(th.list_sel);
    } else {
        let hover = th.hover;
        d = d.hover(move |this| this.bg(hover));
    }
    if !tip.is_empty() {
        let tip = tip.to_string();
        d = d.tooltip(move |_, cx| tooltip_view(tip.clone(), cx));
    }
    d
}

/// A small dark pill used as a `.tooltip(..)` body.
pub struct TooltipText {
    pub text: SharedString,
    pub th: Theme,
}

impl gpui::Render for TooltipText {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let text = self.text.clone();
        let th = self.th.clone();
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(5.))
            .bg(th.list_sel)
            .border_1()
            .border_color(th.border_strong)
            .text_size(px(12.))
            .text_color(th.text)
            .child(text)
    }
}

pub fn tooltip_view(text: String, cx: &mut App) -> AnyView {
    // The tooltip's theme is filled in by `tooltip_for` callers that have one; this
    // fallback uses the dark palette (tooltips are transient chrome either way).
    cx.new(|_| TooltipText { text: text.into(), th: Theme::warm_dark() }).into()
}

pub fn tooltip_for(text: String, th: Theme) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |_, cx| cx.new(|_| TooltipText { text: text.clone().into(), th: th.clone() }).into()
}

/// File-type glyph: a Lucide file shape by category, tinted with the language's colour (colours
/// from the Seti table in `seti.rs`).
pub fn file_icon(name: &str) -> (char, Col) {
    let lower = name.to_ascii_lowercase();
    let colour = seti::BY_NAME
        .binary_search_by(|e| e.0.cmp(lower.as_str()))
        .ok()
        .map(|i| seti::BY_NAME[i].2)
        .or_else(|| {
            // longest matching extension first: "d.ts" before "ts"
            let mut dot = lower.find('.');
            while let Some(i) = dot {
                let ext = &lower[i + 1..];
                if let Ok(j) = seti::BY_EXT.binary_search_by(|e| e.0.cmp(ext)) {
                    return Some(seti::BY_EXT[j].2);
                }
                dot = lower[i + 1..].find('.').map(|k| k + i + 1);
            }
            None
        })
        .unwrap_or(seti::DEFAULT.1);
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let glyph = match (lower.as_str(), ext) {
        (n, _) if n.ends_with(".lock") || n == "cargo.lock" || n.ends_with("-lock.json") => FILE_LOCK,
        ("dockerfile" | "makefile" | "justfile" | ".gitignore" | ".gitattributes" | ".editorconfig" | ".env", _) => FILE_CONFIG,
        (_, "md" | "mdx" | "markdown" | "txt" | "rst" | "adoc" | "org" | "tex") => FILE_TEXT,
        (_, "json" | "jsonc" | "json5") => FILE_JSON,
        (_, "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "xml" | "plist" | "env" | "properties") => FILE_CONFIG,
        (_, "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" | "nu") => FILE_TERMINAL,
        (_, "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "icns" | "bmp" | "avif" | "tiff") => FILE_IMAGE,
        (_, "mp4" | "mov" | "webm" | "mkv" | "avi") => FILE_VIDEO,
        (_, "mp3" | "wav" | "flac" | "ogg" | "m4a") => FILE_AUDIO,
        (_, "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "7z" | "zst" | "dmg" | "jar") => FILE_ARCHIVE,
        (_, "csv" | "tsv" | "xlsx" | "parquet") => FILE_SHEET,
        (_, "sql" | "db" | "sqlite") => FILE_DB,
        (_, "ttf" | "otf" | "woff" | "woff2") => FILE_FONT,
        (_, "") => FILE,
        _ if colour != seti::DEFAULT.1 => FILE_CODE,
        _ => FILE,
    };
    (glyph, hex(colour))
}

/// Glyph + colour for a symbol kind.
pub fn symbol_icon(k: Kind) -> (char, Col) {
    match k {
        Kind::Function | Kind::Method => (SYMBOL_METHOD, hex(0xb180d7)),
        Kind::Type => (SYMBOL_CLASS, hex(0xee9d28)),
        Kind::Impl => (SYMBOL_STRUCT, hex(0xee9d28)),
        Kind::Module => (SYMBOL_NAMESPACE, hex(0xc0bcb1)),
        Kind::Constant => (SYMBOL_CONSTANT, hex(0x75beff)),
        Kind::Variable => (SYMBOL_VARIABLE, hex(0x75beff)),
        Kind::Macro => (SYMBOL_KEYWORD, hex(0xc0bcb1)),
        Kind::Heading => (SYMBOL_STRING, hex(0xc0bcb1)),
    }
}

fn mono_candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    if let Ok(p) = std::env::var("SLATE_FONT") {
        v.push(p.into());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    for dir in [home.join("Library/Fonts"), PathBuf::from("/Library/Fonts"), home.join(".local/share/fonts"), PathBuf::from("/usr/share/fonts/truetype/jetbrains-mono")] {
        for name in [
            "JetBrainsMonoNerdFont-Regular.ttf",
            "JetBrainsMonoNerdFontMono-Regular.ttf",
            "FiraCodeNerdFont-Regular.ttf",
            "CascadiaCodeNF.ttf",
            "JetBrainsMono-Regular.ttf",
            "JetBrainsMonoNL-Regular.ttf",
            "FiraCode-Regular.ttf",
            "CascadiaCode.ttf",
        ] {
            v.push(dir.join(name));
        }
    }
    v.push("/System/Library/Fonts/SFNSMono.ttf".into());
    v.push("/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts/SFMono-Regular.otf".into());
    v.push("/System/Library/Fonts/Menlo.ttc".into());
    v.push("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".into());
    v
}

/// Register the Lucide icon font and the best available code font, remembering the family
/// name GPUI knows each by (the names that appear after `add_fonts` runs).
pub fn setup_fonts(cx: &App) {
    let names = |cx: &App| -> HashSet<String> { cx.text_system().all_font_names().into_iter().collect() };
    let fresh = |before: &HashSet<String>, after: &HashSet<String>| -> Option<String> {
        after.difference(before).filter(|n| !n.is_empty()).min().cloned()
    };

    let before = names(cx);
    if cx.text_system().add_fonts(vec![Cow::Borrowed(LUCIDE_TTF)]).is_ok() {
        let fam = fresh(&before, &names(cx)).unwrap_or_else(|| "lucide".into());
        let _ = ICON_FAMILY.set(fam);
    }

    // code font: register the first candidate file we find, else pick by name
    let mut registered = false;
    for p in mono_candidates() {
        if let Ok(data) = std::fs::read(&p) {
            let before = names(cx);
            if cx.text_system().add_fonts(vec![Cow::Owned(data)]).is_ok() {
                if let Some(fam) = fresh(&before, &names(cx)) {
                    let _ = MONO_FAMILY.set(fam);
                    registered = true;
                }
            }
            break;
        }
    }
    if !registered {
        let all = names(cx);
        let pick: String = ["JetBrainsMono Nerd Font", "JetBrainsMono NF", "FiraCode Nerd Font", "CaskaydiaCove Nerd Font", "JetBrains Mono", "Fira Code", "Cascadia Code", "SF Mono", "Menlo", "DejaVu Sans Mono"]
            .iter()
            .find(|n| all.contains(**n))
            .map(|s| s.to_string())
            .or_else(|| all.iter().find(|n| n.contains("Mono")).cloned())
            .unwrap_or_else(|| "Menlo".to_string());
        let _ = MONO_FAMILY.set(pick);
    }
    if !cfg!(target_os = "macos") {
        let all = names(cx);
        if let Some(f) = ["IBM Plex Sans", "Inter", "Noto Sans", "Ubuntu", "Cantarell", "Open Sans", "DejaVu Sans", "Liberation Sans", "Segoe UI"].iter().find(|n| all.contains(**n)) {
            let _ = PROSE_FAMILY.set(f.to_string());
        }
    }
    let _ = Path::new(""); // silence unused-import warnings on some paths
}

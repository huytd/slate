//! The application shell. Layout: our own split-tree of tab groups fills the window with their
//! pill tabs in the title row; beside it a navigator column (icon rail + panel card) switches
//! between Files, Changes, Outline and Search — the rail's bottom holds the terminal toggle,
//! the dock-side toggle and settings, while the card footer is a slim status row (branch,
//! cursor). Also global actions/shortcuts, navigation history and persistence.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, App as GpuiApp, Bounds, ClipboardItem, Context, Div, Entity, IntoElement, KeyBinding, MouseButton, MouseMoveEvent, PathPromptOptions, Pixels, Point, Render, SharedString, Subscription, Task,
    Window, canvas, div, prelude::*, px, size, uniform_list,
};
use serde::{Deserialize, Serialize};

use crate::doc::Doc;
use crate::diff;
use crate::editor::{EditorCtx, EditorEvent, EditorView, MAC, editor_element};
use crate::icons::{self, icon_el};
use crate::input::InputEvent;
use crate::palette::{Palette, Sources, Target, push_recent};
use crate::panels::{self, FileTree, Outline, PanelAction, Search, doc_symbols};
use crate::review::{Review, ReviewAction};
use crate::symbols::{self, Index};
use crate::syntax::{BUILTIN_THEME, Syntax};
use crate::terminal::{TermCtx, TermView, terminal_element};
use crate::theme::{Col, Theme, mul_alpha};

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Debug)]
pub enum Tab {
    Welcome,
    Editor(PathBuf),
    Review,
    SearchResults,
    Terminal(u32),
}

/// True for the pseudo-paths backing unnamed (never-saved) editor tabs
/// created with Cmd+T (`untitled`, `untitled-2`, …). Such tabs survive a
/// layout restore even though no file exists on disk yet.
fn is_untitled_path(p: &Path) -> bool {
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else { return false };
    if name == "untitled" {
        return true;
    }
    match name.strip_prefix("untitled-") {
        Some(s) => !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()),
        None => false,
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum LastFocus {
    Editor(PathBuf),
    Terminal(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Explorer,
    Scm,
    Outline,
}

fn def_true() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
struct Settings {
    font_size: f32,
    theme: String,
    #[serde(default = "def_true")]
    minimap: bool,
    /// Dock the navigator on the left instead of the right.
    #[serde(default)]
    nav_left: bool,
    /// Copy terminal selections to the clipboard on mouse-up.
    #[serde(default)]
    copy_on_select: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { font_size: 13.5, theme: BUILTIN_THEME.into(), minimap: true, nav_left: false, copy_on_select: false }
    }
}

#[derive(Clone)]
struct Loc {
    path: PathBuf,
    line: usize,
    col: usize,
}

/// Command palette entries (`>`). Shortcuts are looked up from the keymap
/// (`shortcut`), never written by hand.
pub const COMMANDS: &[&str] = &[
    "Go to File",
    "Go to Symbol in Workspace",
    "Go to Symbol in Editor",
    "Go to Line",
    "Go to Definition",
    "Find References",
    "Go Back",
    "Go Forward",
    "Search: Find in Files",
    "View: Show Files",
    "View: Show Changes",
    "View: Toggle Navigator",
    "View: Dock Navigator Left",
    "View: Dock Navigator Right",
    "View: Toggle Terminal Panel",
    "View: Toggle Minimap",
    "Markdown: Toggle Preview",
    "View: Show Outline",
    "Terminal: New Terminal",
    "Terminal: Focus Terminal",
    "Terminal: Toggle Copy on Select",
    "Review: Open Changes",
    "File: Save",
    "File: Save All",
    "View: Close Editor",
    "Symbols: Reindex Workspace",
    "Git: Refresh",
    "View: Zoom In (editor font)",
    "View: Zoom Out (editor font)",
    "View: Reset Zoom",
    "View: Reset Layout",
    "File: New Window",
    "File: New Untitled Tab",
    "File: Open Folder…",
    "Shell Command: Install 'slate' Command in PATH",
    "Preferences: Next Color Theme",
];

/// A GPUI keystroke spec (`"cmd-shift-r"`) as a label: macOS glyphs in
/// Apple's order (⌃⌥⇧⌘), or `Ctrl+Shift+R` elsewhere.
pub fn format_keys(keys: &str, mac: bool) -> String {
    let parts: Vec<&str> = keys.split('-').collect();
    let (mods, key) = parts.split_at(parts.len() - 1);
    let has = |m: &str| mods.contains(&m);
    let key = match key[0] {
        "minus" => "-".to_string(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "enter" => if mac { "↩".into() } else { "Enter".into() },
        "backspace" => if mac { "⌫".into() } else { "Backspace".into() },
        "escape" => "Esc".into(),
        "tab" => "Tab".into(),
        k => k.to_uppercase(),
    };
    if mac {
        let mut out = String::new();
        for (m, g) in [("ctrl", "⌃"), ("alt", "⌥"), ("shift", "⇧"), ("cmd", "⌘")] {
            if has(m) {
                out.push_str(g);
            }
        }
        out + &key
    } else {
        let mut out: Vec<String> = vec![];
        for (m, g) in [("ctrl", "Ctrl"), ("cmd", "Super"), ("alt", "Alt"), ("shift", "Shift")] {
            if has(m) {
                out.push(g.to_string());
            }
        }
        out.push(key);
        out.join("+")
    }
}

/// The app action a palette command shares with a key binding, if any.
fn command_action(cmd: &str) -> Option<Box<dyn gpui::Action>> {
    Some(match cmd {
        "Go to File" => Box::new(AppGoToFile),
        "Go to Symbol in Workspace" => Box::new(AppGoToSymbolWs),
        "Go to Symbol in Editor" => Box::new(AppGoToSymbolFile),
        "Go to Line" => Box::new(AppGoToLine),
        "Go to Definition" => Box::new(AppGoToDef),
        "Find References" => Box::new(AppFindRefs),
        "Go Back" => Box::new(AppHistoryBack),
        "Go Forward" => Box::new(AppHistoryFwd),
        "Search: Find in Files" => Box::new(AppFindInFiles),
        "View: Show Files" => Box::new(AppShowFiles),
        "Markdown: Toggle Preview" => Box::new(AppToggleMarkdown),
        "View: Show Changes" => Box::new(AppShowChanges),
        "View: Toggle Navigator" => Box::new(AppToggleNav),
        "View: Toggle Terminal Panel" => Box::new(AppTogglePanel),
        "Terminal: New Terminal" => Box::new(AppNewTerminal),
        "Terminal: Focus Terminal" => Box::new(AppFocusTerminal),
        "File: Save" => Box::new(AppSave),
        "File: Save All" => Box::new(AppSaveAll),
        "View: Close Editor" => Box::new(AppCloseTab),
        "View: Zoom In (editor font)" => Box::new(AppZoomIn),
        "View: Zoom Out (editor font)" => Box::new(AppZoomOut),
        "View: Reset Zoom" => Box::new(AppZoomReset),
        "File: New Window" => Box::new(AppNewWindow),
        "File: New Untitled Tab" => Box::new(AppNewEditorTab),
        "File: Open Folder…" => Box::new(AppOpenFolder),
        "Commands" => Box::new(AppCmdPalette),
        _ => return None,
    })
}

/// Shortcut label for every command, from the first app-level binding of its action.
fn shortcut_labels(mac: bool) -> HashMap<&'static str, String> {
    let (_, defs) = keymap(mac);
    COMMANDS
        .iter()
        .chain(&["Commands"])
        .filter_map(|&c| {
            let action = command_action(c)?;
            // An app-level binding if there is one, else the scoped one (the
            // markdown toggle is bound in the editor and the markdown view only).
            let def = defs
                .iter()
                .find(|d| matches!(d.ctx, None | Some("Slate")) && d.action.partial_eq(action.as_ref()))
                .or_else(|| defs.iter().find(|d| d.action.partial_eq(action.as_ref())))?;
            Some((c, format_keys(&def.keys, mac)))
        })
        .collect()
}

/// This platform's shortcut for a palette command ("" if unbound).
pub fn shortcut(cmd: &str) -> &'static str {
    static LABELS: OnceLock<HashMap<&'static str, String>> = OnceLock::new();
    LABELS.get_or_init(|| shortcut_labels(MAC)).get(cmd).map(String::as_str).unwrap_or("")
}

/// This platform's shortcut for an editor action, as the editor binds it in
/// `defs` ("" if unbound).
fn editor_shortcut(defs: &[KeyDef], action: &dyn gpui::Action) -> String {
    defs.iter().find(|d| d.ctx == Some("SlateEditor && !FindBar") && d.action.partial_eq(action)).map(|d| format_keys(&d.keys, MAC)).unwrap_or_default()
}

/// Palette commands with their shortcut labels.
pub fn commands_with_keys() -> &'static [(&'static str, &'static str)] {
    static LIST: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    LIST.get_or_init(|| COMMANDS.iter().map(|&c| (c, shortcut(c))).collect())
}

/// Welcome page chips: (label, command). The key shown is the command's shortcut.
const WELCOME_CHIPS: &[(&str, &str)] = &[
    ("Symbols", "Go to Symbol in Workspace"),
    ("Search", "Search: Find in Files"),
    ("Changes", "View: Show Changes"),
    ("Terminal", "Terminal: Focus Terminal"),
];
const WELCOME_CHIPS_NO_FOLDER: &[(&str, &str)] = &[("Terminal", "Terminal: Focus Terminal"), ("Commands", "Commands")];

/// A randomised hue (0–360°) for the frame gradient, seeded per window from
/// the clock, pid and workspace path (xorshift64*) so each launch tints the
/// sidebar-side corner differently.
fn random_hue(root: &Path) -> f32 {
    let mut seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x2545_f491);
    seed ^= (std::process::id() as u64) << 32;
    for b in root.as_os_str().as_encoded_bytes() {
        seed = seed.wrapping_mul(0x100_0000_01b3).wrapping_add(*b as u64 + 0x9e37);
    }
    seed ^= seed >> 12;
    seed ^= seed << 25;
    seed ^= seed >> 27;
    let v = seed.wrapping_mul(0x2545_f4914f6cdd1d);
    ((v >> 11) % 3600) as f32 / 10.0
}

/// Trim `s` to at most `max` chars, ending in an ellipsis when cut.
fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

pub fn tooltip_any(text: String, th: Theme, cx: &mut GpuiApp) -> AnyView {
    cx.new(|_| icons::TooltipText { text: text.into(), th }).into()
}

// ── layout tree ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Dir {
    Row,
    Col,
}

#[derive(Clone, Serialize, Deserialize)]
enum NodeKind {
    Leaf { tabs: Vec<Tab>, active: usize },
    Split { dir: Dir, ratio: f32, a: Box<Node>, b: Box<Node> },
}

#[derive(Clone, Serialize, Deserialize)]
struct Node {
    id: u64,
    kind: NodeKind,
}

impl Node {
    fn leaf(id: u64, tabs: Vec<Tab>) -> Node {
        let active = 0;
        Node { id, kind: NodeKind::Leaf { tabs, active } }
    }
    fn is_empty_leaf(&self) -> bool {
        matches!(&self.kind, NodeKind::Leaf { tabs, .. } if tabs.is_empty())
    }
    fn collect_tabs(&self, out: &mut Vec<(u64, Tab)>) {
        match &self.kind {
            NodeKind::Leaf { tabs, .. } => {
                for t in tabs {
                    out.push((self.id, t.clone()));
                }
            }
            NodeKind::Split { a, b, .. } => {
                a.collect_tabs(out);
                b.collect_tabs(out);
            }
        }
    }
    fn first_leaf(&self) -> u64 {
        match &self.kind {
            NodeKind::Leaf { .. } => self.id,
            NodeKind::Split { a, .. } => a.first_leaf(),
        }
    }
    fn top_leaves(&self, out: &mut Vec<u64>) {
        match &self.kind {
            NodeKind::Leaf { .. } => out.push(self.id),
            NodeKind::Split { dir: Dir::Col, a, .. } => a.top_leaves(out),
            NodeKind::Split { dir: Dir::Row, a, b, .. } => {
                a.top_leaves(out);
                b.top_leaves(out);
            }
        }
    }
    fn find_leaf_mut(&mut self, id: u64) -> Option<&mut Node> {
        if self.id == id {
            return Some(self);
        }
        match &mut self.kind {
            NodeKind::Split { a, b, .. } => a.find_leaf_mut(id).or_else(|| b.find_leaf_mut(id)),
            _ => None,
        }
    }
    fn find_leaf(&self, id: u64) -> Option<&Node> {
        if self.id == id {
            return Some(self);
        }
        match &self.kind {
            NodeKind::Split { a, b, .. } => a.find_leaf(id).or_else(|| b.find_leaf(id)),
            _ => None,
        }
    }
    fn leaf_of_tab(&self, tab: &Tab) -> Option<u64> {
        match &self.kind {
            NodeKind::Leaf { tabs, .. } => tabs.contains(tab).then_some(self.id),
            NodeKind::Split { a, b, .. } => a.leaf_of_tab(tab).or_else(|| b.leaf_of_tab(tab)),
        }
    }
    /// Remove a tab; collapse empty leaves. Returns true if found.
    /// Replace `old` with `new` wherever it is open (a buffer was renamed).
    fn retarget_tab(&mut self, old: &Tab, new: Tab) {
        match &mut self.kind {
            NodeKind::Leaf { tabs, .. } => {
                for t in tabs.iter_mut().filter(|t| *t == old) {
                    *t = new.clone();
                }
            }
            NodeKind::Split { a, b, .. } => {
                a.retarget_tab(old, new.clone());
                b.retarget_tab(old, new);
            }
        }
    }

    fn remove_tab(&mut self, tab: &Tab) -> bool {
        match &mut self.kind {
            NodeKind::Leaf { tabs, active } => {
                if let Some(i) = tabs.iter().position(|t| t == tab) {
                    tabs.remove(i);
                    if *active >= tabs.len() && !tabs.is_empty() {
                        *active = tabs.len() - 1;
                    }
                    true
                } else {
                    false
                }
            }
            NodeKind::Split { a, b, .. } => {
                let found = a.remove_tab(tab) || b.remove_tab(tab);
                if found {
                    if a.is_empty_leaf() {
                        let keep = (**b).clone();
                        *self = keep;
                    } else if b.is_empty_leaf() {
                        let keep = (**a).clone();
                        *self = keep;
                    }
                }
                found
            }
        }
    }
    fn retain_tabs(&mut self, keep: &dyn Fn(&Tab) -> bool) {
        match &mut self.kind {
            NodeKind::Leaf { tabs, active } => {
                tabs.retain(keep);
                if *active >= tabs.len() && !tabs.is_empty() {
                    *active = tabs.len() - 1;
                }
            }
            NodeKind::Split { a, b, .. } => {
                a.retain_tabs(keep);
                b.retain_tabs(keep);
                if a.is_empty_leaf() {
                    let keep_node = (**b).clone();
                    *self = keep_node;
                } else if b.is_empty_leaf() {
                    let keep_node = (**a).clone();
                    *self = keep_node;
                }
            }
        }
    }
    fn max_id(&self) -> u64 {
        match &self.kind {
            NodeKind::Leaf { .. } => self.id,
            NodeKind::Split { a, b, .. } => self.id.max(a.max_id()).max(b.max_id()),
        }
    }
    fn active_tab(&self) -> Option<Tab> {
        match &self.kind {
            NodeKind::Leaf { tabs, active } => tabs.get(*active).cloned(),
            _ => None,
        }
    }
    /// The tab keyboard focus should go back to when what had it went away
    /// (a picker or a tab closed, the panel hidden): `want` if it is showing,
    /// else whatever its group shows in its place (never switch tabs to
    /// reach a hidden one), else what the group `leaf_hint` shows, else the
    /// first group's tab.
    fn focus_target(&self, want: Option<&Tab>, leaf_hint: Option<u64>) -> Option<Tab> {
        let shown = |id: u64| self.find_leaf(id).and_then(|l| l.active_tab());
        want.and_then(|t| self.leaf_of_tab(t))
            .or(leaf_hint.filter(|id| shown(*id).is_some()))
            .and_then(shown)
            .or_else(|| shown(self.first_leaf()))
    }
}

/// Scroll state of one group's tab strip.
struct TabStrip {
    scroll: gpui::ScrollHandle,
    /// The active tab and tab count it was last scrolled for.
    shown: Option<(usize, usize)>,
}

/// Whether the tab strip should bring the active tab into view: when it
/// changed, or tabs were opened or closed, since the strip was last shown.
fn tab_strip_should_scroll(shown: Option<(usize, usize)>, active: usize, n: usize) -> bool {
    shown != Some((active, n))
}

/// Whether tabs are hidden past the (left, right) edge of the strip, from
/// last frame's layout: `view` is the strip, `first`/`last` the first and
/// last tab before scrolling, `offset` the scroll offset (negative).
fn tab_overflow(view: Bounds<Pixels>, first: Option<Bounds<Pixels>>, last: Option<Bounds<Pixels>>, offset: Point<Pixels>) -> (bool, bool) {
    let (Some(first), Some(last)) = (first, last) else { return (false, false) };
    let slack = px(0.5);
    (first.left() + offset.x < view.left() - slack, last.right() + offset.x > view.right() + slack)
}

/// A fresh window's layout: just the welcome/editor pane. The terminal panel
/// starts hidden (⌘J brings it back); no shell is spawned until then.
fn default_layout() -> Node {
    Node::leaf(1, vec![Tab::Welcome])
}

/// Tab row height: GAP above and below the pills, matching the 6px frame
/// padding on the other sides (pill top = card top − GAP).
const TAB_BAR_H: f32 = 36.0;
const PILL_TOP: f32 = 0.0;
const PILL_H: f32 = 24.0;
const GAP: f32 = 6.0;
const TRAFFIC_W: f32 = if MAC { 72.0 } else { 4.0 };
/// A terminal tab shows a busy dot for this long after its last output.
const TERM_BUSY_FOR: Duration = Duration::from_millis(1200);
const NAV_BTNS_W: f32 = 52.0;
const FOOTER_H: f32 = 26.0;
/// Width of the navigator's icon rail (view switchers + bottom actions).
const NAV_RAIL_W: f32 = 40.0;
/// Narrowest navigator the drag handle allows (rail + a still-usable panel).
const NAV_MIN_W: f32 = 264.0;

fn toolbar_w(active: Option<&Tab>) -> f32 {
    match active {
        Some(Tab::Terminal(_)) => 52.0,
        Some(_) => 28.0,
        None => 0.0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone)]
pub struct TabDrag(pub Tab);

gpui::actions!(
    slate_app,
    [
        AppGoToFile,
        AppGoToSymbolWs,
        AppGoToSymbolFile,
        AppGoToLine,
        AppGoToDef,
        AppFindRefs,
        AppFindInFiles,
        AppShowFiles,
        AppShowChanges,
        AppToggleNav,
        AppTogglePanel,
        AppZoomIn,
        AppZoomOut,
        AppZoomReset,
        AppSave,
        AppSaveAll,
        AppCloseTab,
        AppOpenFolder,
        AppNewWindow,
        AppNewEditorTab,
        AppNewTerminal,
        AppFocusTerminal,
        AppActivateTab1,
        AppActivateTab2,
        AppActivateTab3,
        AppActivateTab4,
        AppActivateTab5,
        AppActivateTab6,
        AppActivateTab7,
        AppActivateTab8,
        AppActivateTab9,
        AppHistoryBack,
        AppHistoryFwd,
        AppQuit,
        AppFindInFile,
        AppFindReplace,
        AppCmdPalette,
        AppToggleMarkdown,
    ]
);

pub struct MenuState {
    pos: Point<Pixels>,
    items: Vec<(String, MenuAction)>,
    height: Option<f32>,
    /// Item picked with the arrow keys (Enter runs it).
    sel: Option<usize>,
}

const MENU_W: f32 = 250.0;
const MENU_ITEM_H: f32 = 26.0;
const MENU_SEP_H: f32 = 9.0;
const MENU_PAD: f32 = 4.0;
/// Separator label in a menu's item list.
const MENU_SEP: &str = "—";

/// A menu's size: fixed width; its items' height, or `list_h` for a
/// scrolling list.
fn menu_size(labels: &[&str], list_h: Option<f32>) -> gpui::Size<Pixels> {
    let h = list_h.unwrap_or_else(|| labels.iter().map(|l| if *l == MENU_SEP { MENU_SEP_H } else { MENU_ITEM_H }).sum());
    size(px(MENU_W), px(h + 2.0 * MENU_PAD + 2.0))
}

/// Where a menu opened at `pos` goes so all of it is on screen: it opens to
/// the left of / above the pointer when there is no room to the right /
/// below, and is pushed back inside the window as a last resort.
fn menu_origin(pos: Point<Pixels>, menu: gpui::Size<Pixels>, view: gpui::Size<Pixels>) -> Point<Pixels> {
    let m = px(4.);
    let place = |p: Pixels, len: Pixels, room: Pixels| {
        let p = if p + len > room - m { p - len } else { p };
        p.min(room - m - len).max(m)
    };
    gpui::point(place(pos.x, menu.width, view.width), place(pos.y, menu.height, view.height))
}

/// The next item from `sel` going `down` (or up), skipping separators and
/// wrapping around; the first (or last) item when nothing is picked yet.
fn menu_step(labels: &[&str], sel: Option<usize>, down: bool) -> Option<usize> {
    let n = labels.len();
    let mut i = sel;
    for _ in 0..n {
        let next = match (i, down) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        if labels[next] != MENU_SEP {
            return Some(next);
        }
        i = Some(next);
    }
    None
}

/// A file tree row's menu: open a file (here or in a new group to the
/// right), a terminal in the folder, the path.
fn tree_menu_items(abs: &Path, rel: &str, is_dir: bool, expanded: bool) -> Vec<(String, MenuAction)> {
    let sep = || (MENU_SEP.to_string(), MenuAction::HidePanel);
    let mut v = vec![];
    if is_dir {
        v.push((if expanded { "Collapse" } else { "Expand" }.to_string(), MenuAction::ToggleFolder(rel.to_string())));
        v.push(("Open in Terminal".into(), MenuAction::TerminalAt(abs.to_path_buf())));
    } else {
        v.push(("Open".into(), MenuAction::OpenFile(abs.to_path_buf())));
        v.push(("Open to the Side".into(), MenuAction::OpenToSide(abs.to_path_buf())));
        v.push(sep());
        let dir = abs.parent().unwrap_or(abs).to_path_buf();
        v.push(("Open Folder in Terminal".into(), MenuAction::TerminalAt(dir)));
    }
    v.push(sep());
    v.push(("Copy Path".into(), MenuAction::CopyPath(abs.to_path_buf())));
    v.push(("Copy Relative Path".into(), MenuAction::CopyRel(abs.to_path_buf())));
    v
}

/// A menu label and its shortcut, written as "Label   Shortcut".
fn split_shortcut(label: &str) -> (&str, Option<&str>) {
    match label.split_once("   ") {
        Some((l, k)) if !k.trim().is_empty() => (l, Some(k.trim())),
        _ => (label, None),
    }
}

#[derive(Clone)]
enum MenuAction {
    SplitRight(u64),
    SplitDown(u64),
    CloseOthers(u64),
    CloseAll(u64),
    Reveal(PathBuf),
    CopyPath(PathBuf),
    CopyRel(PathBuf),
    SplitTerminal(u64),
    KillTerminal(u32),
    HidePanel,
    SetTheme(String),
    Palette,
    ZoomIn,
    ZoomOut,
    ResetLayout,
    TogglePanel,
    HideNav,
    DockNavLeft,
    DockNavRight,
    ToggleMinimap,
    OpenDiff(usize),
    OpenInEditor { rel: String, line: usize },
    ToggleViewed(usize),
    RevertFile(usize),
    RevertHunk(usize, usize),
    Editor(PathBuf, crate::editor::EdMenu),
    OpenFile(PathBuf),
    OpenToSide(PathBuf),
    TerminalAt(PathBuf),
    ToggleFolder(String),
}

struct DragSplit {
    id: u64,
    container: Bounds<Pixels>,
}

pub struct AppView {
    root: PathBuf,
    syntax: Arc<Syntax>,
    theme: Theme,
    settings: Settings,
    docs: HashMap<PathBuf, Entity<EditorView>>,
    terms: HashMap<u32, Entity<TermView>>,
    /// Markdown tabs' view mode and parse, by path.
    md: HashMap<PathBuf, crate::markdown::Preview>,
    term_errors: HashMap<u32, String>,
    layout: Node,
    next_id: u64,
    files: Arc<Vec<String>>,
    files_rx: Option<Receiver<Result<Vec<String>, String>>>,
    index: Index,
    index_ready: bool,
    index_rx: Option<Receiver<Result<Index, String>>>,
    /// In-flight on-demand definition lookup (name, origin file, results).
    def_rx: Option<(String, Option<String>, Receiver<Result<Vec<symbols::Symbol>, String>>)>,
    index_time: Option<Duration>,
    index_started: Instant,
    pub(crate) tree: FileTree,
    outline: Outline,
    pub(crate) search: Search,
    pub(crate) review: Review,
    pub(crate) palette: Palette,
    active_doc: Option<PathBuf>,
    focused_leaf: Option<u64>,
    focus_editor: Option<PathBuf>,
    focus_term: Option<u32>,
    /// Focused handle when a pending focus request was first seen;
    /// requests retry while focus is still there (or nowhere/root).
    focus_editor_baseline: Option<Option<gpui::FocusHandle>>,
    focus_term_baseline: Option<Option<gpui::FocusHandle>>,
    /// Focus the review pane once it is rendered (see `focus_editor`): what
    /// was focused when `render` first saw the request (None until then,
    /// Some(None) if nothing), and the frames left to try.
    focus_review: Option<(Option<Option<gpui::FocusHandle>>, u8)>,
    /// Each group's tab strip scroll, keyed by leaf id.
    tab_strips: HashMap<u64, TabStrip>,
    /// Last editor/terminal that actually held GPUI focus; restored when
    /// focus falls back to root/nothing (startup, pane close).
    last_focused: Option<LastFocus>,
    back: Vec<Loc>,
    fwd: Vec<Loc>,
    recent: Vec<String>,
    status: Option<(String, Instant)>,
    layout_file: PathBuf,
    last_layout: String,
    last_save_check: Instant,
    last_disk_check: Instant,
    /// Terminals whose tab shows the busy dot, as of the last tick.
    busy_terms: Vec<u32>,
    last_focus_refresh: Instant,
    last_files_reload: Instant,
    confirm_close: Option<PathBuf>,
    confirm_quit: bool,
    allow_quit: bool,
    /// Handle to the window this view lives in, captured on every render.
    /// `cx.active_window()` can be stale or None (it maps to NSApp.mainWindow),
    /// so quitting via the confirm dialog uses this instead.
    own_window: Option<AnyWindowHandle>,
    nav_visible: bool,
    nav_width: f32,
    /// Randomised hue (degrees) of the frame gradient's origin colour,
    /// picked once per window at startup.
    frame_hue: f32,
    dragging_nav: bool,
    view: View,
    hidden_panel: Vec<Tab>,
    no_folder: bool,
    menu: Option<MenuState>,
    dragging_split: Option<DragSplit>,
    dragging_tab: Option<Tab>,
    hover_edge: Option<(u64, Edge)>,
    split_bounds: HashMap<u64, Bounds<Pixels>>,
    leaf_bounds: HashMap<u64, Bounds<Pixels>>,
    review_focus: gpui::FocusHandle,
    root_focus: gpui::FocusHandle,
    focus_lost_registered: bool,
    base_synced: bool,
    cached_syms: Arc<Vec<crate::symbols::Symbol>>,
    cached_sym_line: usize,
    was_active: bool,
    _subs: Vec<Subscription>,
    _ticker: Task<()>,
}

pub(crate) fn config_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    if MAC {
        home.join("Library/Application Support/slate")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("slate")
    }
}

fn hash_path(p: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    format!("{:016x}", h.finish())
}

impl AppView {
    pub fn new(root: PathBuf, open: Option<PathBuf>, base: Option<String>, no_folder: bool, cx: &mut Context<Self>) -> AppView {
        let cfg = config_dir();
        let settings: Settings = std::fs::read_to_string(cfg.join("settings.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let syntax = Syntax::new(&settings.theme);
        let theme = Theme::for_background(syntax.background());
        let layout_file = cfg.join("layouts").join(format!("v3-{}.json", hash_path(&root)));
        let mut layout: Node = std::fs::read_to_string(&layout_file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(default_layout);
        layout.retain_tabs(&|t| match t {
            Tab::Editor(p) => p.is_file() || is_untitled_path(p),
            _ => true,
        });
        // The terminal panel is off by default: move any terminals saved in the
        // layout into the hidden panel (⌘J brings them back; no shell spawns
        // until then). Editors and splits are left as they were.
        let mut all = vec![];
        layout.collect_tabs(&mut all);
        let hidden_panel: Vec<Tab> = all.iter().filter(|(_, t)| matches!(t, Tab::Terminal(_))).map(|(_, t)| t.clone()).collect();
        for t in &hidden_panel {
            layout.remove_tab(t);
        }
        let mut all = vec![];
        layout.collect_tabs(&mut all);
        if all.is_empty() {
            layout = default_layout();
        }
        let next_id = layout.max_id() + 1;
        let theme0 = theme.clone();
        let palette = Palette::new(cx);
        palette.style_input(&theme0, cx);
        let search = Search::new(&root, cx);
        search.style_input(&theme0, cx);
        let review = Review::new(&root, base, syntax.clone(), cx);
        review.style_base_input(&theme0, cx);
        let review_focus = cx.focus_handle();
        let root_focus = cx.focus_handle();
        let frame_hue = random_hue(&root);

        let mut app = AppView {
            tree: FileTree::new(&root),
            outline: Outline::default(),
            search,
            review,
            palette,
            root,
            syntax,
            theme,
            settings,
            docs: HashMap::new(),
            terms: HashMap::new(),
            md: HashMap::new(),
            term_errors: HashMap::new(),
            layout,
            next_id,
            files: Arc::new(vec![]),
            files_rx: None,
            index: Index::default(),
            index_ready: false,
            index_rx: None,
            def_rx: None,
            index_time: None,
            index_started: Instant::now(),
            active_doc: None,
            focused_leaf: None,
            focus_editor: None,
            focus_term: None,
            focus_editor_baseline: None,
            focus_review: None,
            tab_strips: HashMap::new(),
            focus_term_baseline: None,
            last_focused: None,
            back: vec![],
            fwd: vec![],
            recent: vec![],
            status: None,
            layout_file,
            last_layout: String::new(),
            last_save_check: Instant::now(),
            last_disk_check: Instant::now(),
            busy_terms: vec![],
            last_focus_refresh: Instant::now(),
            last_files_reload: Instant::now(),
            confirm_close: None,
            confirm_quit: false,
            allow_quit: false,
            own_window: None,
            nav_visible: true,
            nav_width: 312.0,
            frame_hue,
            dragging_nav: false,
            view: View::Explorer,
            hidden_panel,
            menu: None,
            dragging_split: None,
            dragging_tab: None,
            hover_edge: None,
            split_bounds: HashMap::new(),
            leaf_bounds: HashMap::new(),
            review_focus,
            root_focus,
            focus_lost_registered: false,
            base_synced: false,
            cached_syms: Arc::new(vec![]),
            cached_sym_line: 0,
            was_active: true,
            no_folder,
            _subs: vec![],
            _ticker: Task::ready(()),
        };
        // subscriptions: palette input
        {
            let input = app.palette.input.clone();
            let sub = cx.subscribe(&input, |a: &mut AppView, _, ev, cx| match ev {
                InputEvent::Enter => a.palette_choose_selected(cx),
                InputEvent::Escape => {
                    a.palette.close();
                    cx.notify();
                }
                InputEvent::Changed => cx.notify(),
            });
            app._subs.push(sub);
        }
        {
            let input = app.search.input.clone();
            let sub = cx.subscribe(&input, |a: &mut AppView, _, ev, cx| match ev {
                InputEvent::Enter => {
                    let q = a.search.query(cx);
                    a.search.run(&q, a.search.word_flag());
                    cx.notify();
                }
                InputEvent::Changed => {
                    a.search.on_input_changed();
                    cx.notify();
                }
                InputEvent::Escape => {}
            });
            app._subs.push(sub);
        }
        // initial editor for the active doc slot
        let mut all = vec![];
        app.layout.collect_tabs(&mut all);
        app.active_doc = all.iter().find_map(|(_, t)| if let Tab::Editor(p) = t { Some(p.clone()) } else { None });
        app.reload_files();
        app.reindex();
        if let Some(p) = open {
            app.open(&p, None, 0, false, cx);
        }
        // ticker: pumps background channels, disk checks, persistence, terminals
        app._ticker = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            if this.update(cx, |a, cx| a.tick(cx)).is_err() {
                break;
            }
        });
        app
    }

    fn root_name(&self) -> String {
        if self.no_folder {
            return "No Folder Opened".into();
        }
        self.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.root.display().to_string())
    }

    pub fn root_path(&self) -> &Path {
        &self.root
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|_| p.to_string_lossy().to_string())
    }

    fn set_status(&mut self, s: impl Into<String>) {
        self.status = Some((s.into(), Instant::now()));
    }

    fn reload_files(&mut self) {
        if self.no_folder {
            return;
        }
        let (tx, rx) = channel();
        let root = self.root.clone();
        std::thread::spawn(move || {
            let _ = tx.send(symbols::list_files(&root));
        });
        self.files_rx = Some(rx);
    }

    fn reindex(&mut self) {
        if self.no_folder {
            return;
        }
        let (tx, rx) = channel();
        let root = self.root.clone();
        self.index_started = Instant::now();
        std::thread::spawn(move || {
            let _ = tx.send(symbols::index_workspace(&root));
        });
        self.index_rx = Some(rx);
    }

    /// Returns true if anything changed (caller should repaint).
    fn pump(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.files_rx
            && let Ok(r) = rx.try_recv()
        {
            self.files_rx = None;
            changed = true;
            match r {
                Ok(f) => {
                    self.files = Arc::new(f);
                    self.tree.set_files(self.files.clone());
                }
                Err(e) => self.set_status(e),
            }
        }
        if let Some(rx) = &self.index_rx
            && let Ok(r) = rx.try_recv()
        {
            self.index_rx = None;
            changed = true;
            match r {
                Ok(mut idx) => {
                    for (path, entity) in &self.docs {
                        let dirty = entity.read(cx).doc.dirty();
                        if dirty {
                            let rel = entity.read(cx).doc.rel.clone();
                            let syms = doc_symbols(&entity.read(cx).doc);
                            idx.replace_file(&rel, syms);
                            let _ = path;
                        }
                    }
                    self.index = idx;
                    self.index_ready = true;
                    self.index_time = Some(self.index_started.elapsed());
                }
                Err(e) => self.set_status(e),
            }
        }
        if self.review.pump() {
            changed = true;
        }
        if self.search.pump() {
            changed = true;
        }
        if self.search.sync_query(cx) {
            changed = true;
        }
        // Terminals repaint themselves: each TermView owns a wakeup task
        // that drains its backend events and notifies. A shell that exited
        // (but not a failed spawn, whose error stays on screen) closes its
        // tab, as before.
        let mut exited_terms = vec![];
        for (&n, entity) in self.terms.iter() {
            let p = &entity.read(cx).pane;
            if p.exited && p.start_error.is_none() {
                exited_terms.push(n);
            }
        }
        for n in exited_terms {
            self.close_terminal(n);
            changed = true;
        }
        changed
    }

    /// Drain the on-demand definition lookup. Kept separate from `pump` so a
    /// jump never happens in the middle of rendering.
    fn pump_definitions(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((word, from_rel, rx)) = self.def_rx.take() else { return false };
        match rx.try_recv() {
            Ok(r) => {
                match r {
                    Ok(defs) => self.resolve_definitions(&word, from_rel, defs, false, cx),
                    Err(e) => self.set_status(e),
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.def_rx = Some((word, from_rel, rx));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => true,
        }
    }

    /// A PTY exited: drop its tab everywhere (including the hidden terminal panel).
    fn close_terminal(&mut self, n: u32) {
        let tab = Tab::Terminal(n);
        self.layout.remove_tab(&tab);
        self.hidden_panel.retain(|t| *t != tab);
        self.forget_tab(&tab);
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = self.pump(cx);
        changed |= self.pump_definitions(cx);
        // window activation refresh (Finder-launch / focus regain)
        let active = cx.active_window().and_then(|h| h.update(cx, |_, window, _| window.is_window_active()).ok()).unwrap_or(false);
        if active && !self.was_active && self.last_focus_refresh.elapsed() > Duration::from_secs(3) {
            self.last_focus_refresh = Instant::now();
            self.reload_files();
            self.reindex();
            self.review.refresh();
            changed = true;
        }
        self.was_active = active;
        if self.last_disk_check.elapsed() > Duration::from_secs(1) {
            self.last_disk_check = Instant::now();
            let mut reloaded = vec![];
            for entity in self.docs.values() {
                let r = entity.update(cx, |v, cx| {
                    if v.doc.check_disk() {
                        cx.emit(crate::editor::EditorEvent::Changed);
                        cx.notify();
                        Some(v.doc.rel.clone())
                    } else {
                        None
                    }
                });
                if let Some(rel) = r {
                    reloaded.push(rel);
                }
            }
            for r in reloaded {
                self.set_status(format!("Reloaded {r} (changed on disk)"));
                changed = true;
            }
        }
        // Time-driven UI: repaint only while it is changing. The toast fades
        // out over its last half second; a terminal tab's busy dot goes out
        // 1.2 s after the last output.
        if self.status.as_ref().is_some_and(|(_, t)| (3.4..4.2).contains(&t.elapsed().as_secs_f32())) {
            changed = true;
        }
        let mut busy: Vec<u32> = self
            .terms
            .iter()
            .filter(|(_, e)| e.read(cx).pane.last_activity.is_some_and(|t| t.elapsed() < TERM_BUSY_FOR))
            .map(|(&n, _)| n)
            .collect();
        busy.sort_unstable();
        if busy != self.busy_terms {
            self.busy_terms = busy;
            changed = true;
        }
        // outline cache for the active doc
        if let Some(p) = self.active_doc.clone()
            && let Some(entity) = self.docs.get(&p).cloned()
        {
            let (syms, line) = entity.update(cx, |v, _| (v.doc.symbols(), v.doc.line_col().0));
            if !Arc::ptr_eq(&syms, &self.cached_syms) || line != self.cached_sym_line {
                self.cached_syms = syms;
                self.cached_sym_line = line;
                changed = true;
            }
        }
        if let Some((_, t)) = &self.status
            && t.elapsed() > Duration::from_millis(4100)
        {
            self.status = None;
            changed = true;
        }
        self.persist_layout(false);
        if changed {
            cx.notify();
        }
    }

    // ── layout helpers ────────────────────────────────────────────────────────────

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn all_tabs(&self) -> Vec<(u64, Tab)> {
        let mut v = vec![];
        self.layout.collect_tabs(&mut v);
        v
    }

    fn focus_tab(&mut self, tab: &Tab) -> bool {
        if let Some(leaf_id) = self.layout.leaf_of_tab(tab) {
            if let Some(leaf) = self.layout.find_leaf_mut(leaf_id)
                && let NodeKind::Leaf { tabs, active } = &mut leaf.kind
                && let Some(i) = tabs.iter().position(|t| t == tab)
            {
                *active = i;
            }
            self.focused_leaf = Some(leaf_id);
            true
        } else {
            false
        }
    }

    /// Ask for keyboard focus on `tab` from an action handler, where the
    /// window can't be focused directly; `render` applies the request.
    fn request_focus(&mut self, tab: &Tab, cx: &mut Context<Self>) {
        match tab {
            Tab::Editor(p) => self.focus_editor = Some(p.clone()),
            Tab::Terminal(n) => self.focus_term = Some(*n),
            Tab::Review => self.focus_review(cx),
            Tab::SearchResults => self.search.focus_pending = true,
            Tab::Welcome => {}
        }
    }

    /// Focus `tab` from `render`, in this frame. A request is left behind for
    /// editors and terminals in case their element isn't in the tree yet; its
    /// baseline is the focus from before, so the user focusing something else
    /// first cancels it. (A request alone would wait for the next render,
    /// which may only come with the next key, and then steal focus from
    /// whatever that key opened, such as the find bar.)
    fn focus_now(&mut self, tab: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) {
        let before = window.focused(cx);
        match tab {
            Some(Tab::Editor(p)) if self.docs.contains_key(&p) => {
                let fh = self.docs[&p].read(cx).focus_handle.clone();
                window.focus(&fh, cx);
                self.focus_editor = Some(p);
                self.focus_editor_baseline = Some(before);
            }
            Some(Tab::Terminal(n)) if self.terms.contains_key(&n) => {
                let fh = self.terms[&n].read(cx).focus_handle.clone();
                window.focus(&fh, cx);
                self.focus_term = Some(n);
                self.focus_term_baseline = Some(before);
            }
            Some(Tab::Review) => {
                let fh = self.review_focus.clone();
                window.focus(&fh, cx);
            }
            Some(Tab::SearchResults) => {
                let fh = self.search.input.read(cx).focus_handle.clone();
                window.focus(&fh, cx);
            }
            _ => {
                let fh = self.root_focus.clone();
                window.focus(&fh, cx);
            }
        }
    }

    fn editor_leaf(&self) -> Option<u64> {
        if let Some(p) = &self.active_doc
            && let Some(id) = self.layout.leaf_of_tab(&Tab::Editor(p.clone()))
        {
            return Some(id);
        }
        let mut all = vec![];
        self.layout.collect_tabs(&mut all);
        // first leaf holding a main tab: approximate with first such tab's leaf
        all.iter()
            .find(|(_, t)| matches!(t, Tab::Editor(_) | Tab::Welcome | Tab::Review))
            .map(|(id, _)| *id)
    }

    fn terminal_leaf(&self) -> Option<u64> {
        self.all_tabs().into_iter().find(|(_, t)| matches!(t, Tab::Terminal(_))).map(|(id, _)| id)
    }

    fn add_tab_near(&mut self, tab: Tab, leaf: Option<u64>) {
        let target = leaf.or_else(|| Some(self.layout.first_leaf()));
        if let Some(id) = target
            && let Some(leaf_node) = self.layout.find_leaf_mut(id)
            && let NodeKind::Leaf { tabs, active } = &mut leaf_node.kind
        {
            tabs.push(tab.clone());
            *active = tabs.len() - 1;
        }
        self.focus_tab(&tab);
    }

    fn current_loc(&self, cx: &GpuiApp) -> Option<Loc> {
        let p = self.active_doc.as_ref()?;
        let entity = self.docs.get(p)?;
        let d = &entity.read(cx).doc;
        let (line, col) = d.line_col();
        Some(Loc { path: p.clone(), line, col })
    }

    pub fn open_path(&mut self, path: &Path, line: Option<usize>, col: usize, record: bool, cx: &mut Context<Self>) {
        self.open(path, line, col, record, cx);
    }

    fn open(&mut self, path: &Path, line: Option<usize>, col: usize, record: bool, cx: &mut Context<Self>) {
        // A manual open supersedes any in-flight definition lookup, so its
        // late result can't yank you away from where you just went.
        self.def_rx = None;
        let path = if path.is_absolute() { path.to_path_buf() } else { self.root.join(path) };
        if path.is_dir() {
            return;
        }
        if record
            && let Some(l) = self.current_loc(cx)
            && (l.path != path || Some(l.line) != line)
        {
            self.back.push(l);
            if self.back.len() > 100 {
                self.back.remove(0);
            }
            self.fwd.clear();
        }
        let rel = self.rel(&path);
        self.ensure_editor(&path, cx);
        let tab = Tab::Editor(path.clone());
        if !self.focus_tab(&tab) {
            match self.editor_leaf() {
                Some(l) => self.add_tab_near(tab, Some(l)),
                None => {
                    // split a new group above the root
                    let new_id = self.alloc_id();
                    let old = std::mem::replace(&mut self.layout, Node::leaf(new_id, vec![tab.clone()]));
                    old.id;
                    self.layout = Node {
                        id: self.alloc_id(),
                        kind: NodeKind::Split { dir: Dir::Col, ratio: 0.7, a: Box::new(self.layout.clone()), b: Box::new(old) },
                    };
                    self.focus_tab(&tab);
                }
            }
            if self.layout.leaf_of_tab(&Tab::Welcome).is_some() {
                self.layout.remove_tab(&Tab::Welcome);
                self.focus_tab(&Tab::Editor(path.clone()));
            }
        }
        if let Some(l) = line
            && let Some(entity) = self.docs.get(&path).cloned()
        {
            let _ = entity.update(cx, |v, cx| {
                v.doc.goto(l, col);
                cx.notify();
            });
        }
        self.active_doc = Some(path.clone());
        self.focus_editor = Some(path.clone());
        push_recent(&mut self.recent, &rel);
        cx.notify();
    }

    fn ensure_editor(&mut self, path: &Path, cx: &mut Context<Self>) -> Entity<EditorView> {
        if let Some(e) = self.docs.get(path) {
            return e.clone();
        }
        let rel = self.rel(path);
        let doc = Doc::open(path, rel);
        let entity = cx.new(|cx| EditorView::new(doc, cx));
        let p = path.to_path_buf();
        let sub = cx.subscribe(&entity, move |a: &mut AppView, _, ev, cx| match ev {
            EditorEvent::GotoDefinition(w) => {
                let w = w.clone();
                a.goto_definition(&w, cx);
            }
            EditorEvent::FindRefs(w) => {
                let w = w.clone();
                a.find_references(&w, cx);
                cx.notify();
            }
            EditorEvent::Changed => {
                let _ = p;
                cx.notify();
            }
            EditorEvent::ContextMenu(pos) => {
                let items = a.editor_menu_items(&p, cx);
                a.open_menu(*pos, items, None, cx);
            }
        });
        self._subs.push(sub);
        self.docs.insert(path.to_path_buf(), entity.clone());
        entity
    }

    fn ensure_term(&mut self, n: u32, cx: &mut Context<Self>) -> Option<Entity<TermView>> {
        let root = self.root.clone();
        self.ensure_term_cwd(n, &root, cx)
    }

    /// Spawn a terminal in `cwd` (OSC 7 pwd of the focused terminal when
    /// opening a sibling, else the workspace root).
    fn ensure_term_cwd(&mut self, n: u32, cwd: &Path, cx: &mut Context<Self>) -> Option<Entity<TermView>> {
        if let Some(e) = self.terms.get(&n) {
            return Some(e.clone());
        }
        if self.term_errors.contains_key(&n) {
            return None;
        }
        match crate::terminal::TermPane::spawn(cwd) {
            Ok(pane) => {
                let e = cx.new(|cx| TermView::new(pane, cx));
                self.terms.insert(n, e.clone());
                Some(e)
            }
            Err(err) => {
                self.term_errors.insert(n, err);
                None
            }
        }
    }

    fn go_history(&mut self, back: bool, cx: &mut Context<Self>) {
        let loc = if back { self.back.pop() } else { self.fwd.pop() };
        let Some(loc) = loc else { return };
        if let Some(cur) = self.current_loc(cx) {
            if back {
                self.fwd.push(cur);
            } else {
                self.back.push(cur);
            }
        }
        self.open(&loc.path, Some(loc.line), loc.col, false, cx);
    }

    fn goto_definition(&mut self, word: &str, cx: &mut Context<Self>) {
        // Supersede any lookup still in flight from an earlier click.
        self.def_rx = None;
        let from_rel = self.active_doc.as_ref().and_then(|p| self.docs.get(p)).map(|e| e.read(cx).doc.rel.clone());
        let defs = self.indexed_definitions(word, from_rel.as_deref(), cx);
        self.resolve_definitions(word, from_rel, defs, true, cx);
    }

    /// Definition candidates from the workspace index, merged with the live
    /// symbols of the active buffer (which may have unsaved edits).
    fn indexed_definitions(&self, word: &str, from_rel: Option<&str>, cx: &GpuiApp) -> Vec<symbols::Symbol> {
        let mut defs = self.index.definitions(word, from_rel);
        if let Some(entity) = self.active_doc.clone().and_then(|p| self.docs.get(&p).cloned()) {
            let (rel, syms, cur_line) = {
                let d = &entity.read(cx).doc;
                (d.rel.clone(), doc_symbols(d), d.line_col().0)
            };
            defs.retain(|s| *s.path != *rel);
            let mut here: Vec<_> = syms.into_iter().filter(|s| &*s.name == word).collect();
            if here.iter().any(|s| s.kind != symbols::Kind::Impl) || !defs.is_empty() {
                here.retain(|s| s.kind != symbols::Kind::Impl);
            }
            here.extend(defs);
            defs = here;
            if defs.len() > 1 {
                defs.retain(|s| !(*s.path == *rel && s.line as usize == cur_line));
            }
        }
        symbols::rank(defs, from_rel)
    }

    /// Jump to the only candidate, offer a picker for several, or — when the
    /// index comes up empty — look the name up on demand. Only when both
    /// definition stages miss does the jump fall back to global search
    /// (`fallback_global_search`), so Cmd+click never dead-ends on a
    /// definition form the pattern table doesn't recognize.
    fn resolve_definitions(
        &mut self,
        word: &str,
        from_rel: Option<String>,
        defs: Vec<symbols::Symbol>,
        retry: bool,
        cx: &mut Context<Self>,
    ) {
        match defs.len() {
            0 if retry && !word.is_empty() => {
                self.set_status(format!("Looking for definition of ‘{word}’…"));
                let (tx, rx) = channel();
                let root = self.root.clone();
                let name = word.to_string();
                let from = from_rel.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(symbols::find_definitions(&root, &name, from.as_deref()));
                });
                self.def_rx = Some((word.to_string(), from_rel, rx));
            }
            0 if word.is_empty() => self.set_status(format!("No definition found for ‘{word}’")),
            0 => self.fallback_global_search(word, cx),
            1 => {
                let s = &defs[0];
                let p = self.root.join(&*s.path);
                self.open(&p, Some(s.line as usize), s.col as usize, true, cx);
            }
            _ => self.palette.show_defs(word.to_string(), defs, cx),
        }
        cx.notify();
    }

    /// Last resort for a jump: no recognized definition anywhere, so show
    /// exactly what ⌘⇧F global search returns for this word (same
    /// `symbols::search`, same default options) and let the user pick the
    /// occurrence they meant. ⇧F12 remains the explicit whole-word variant.
    fn fallback_global_search(&mut self, word: &str, cx: &mut Context<Self>) {
        self.set_status(format!("No definition found for ‘{word}’ — showing global search results"));
        self.search.run_global(word, cx);
        self.open_search_tab(cx);
        self.search.focus_pending = true;
    }

    fn find_references(&mut self, word: &str, cx: &mut Context<Self>) {
        // Sync the input too: `sync_query` overwrites the query from the
        // input on the next pump, which would clobber a programmatic run.
        self.search.set_query(word, cx);
        self.search.run(word, true);
        self.open_search_tab(cx);
        self.search.focus_pending = true;
    }

    fn show_view(&mut self, v: View) {
        self.view = v;
        self.nav_visible = true;
    }

    fn next_term_id(&self) -> u32 {
        let mut ids: Vec<u32> = self.all_tabs().iter().filter_map(|(_, t)| if let Tab::Terminal(n) = t { Some(*n) } else { None }).collect();
        ids.extend(self.hidden_panel.iter().filter_map(|t| if let Tab::Terminal(n) = t { Some(*n) } else { None }));
        ids.extend(self.terms.keys().copied());
        ids.into_iter().max().unwrap_or(0) + 1
    }

    fn new_terminal(&mut self, cx: &mut Context<Self>) {
        self.new_terminal_in(None, cx);
    }

    /// A new terminal tab, started in `dir` if given (else as `new_terminal`).
    fn new_terminal_in(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        if !self.hidden_panel.is_empty() {
            self.toggle_panel(cx);
        }
        let n = self.next_term_id();
        // Inherit the focused terminal's cwd (OSC 7) when opening a sibling.
        let cwd = dir.filter(|p| p.is_dir()).unwrap_or_else(|| self

            .focused_leaf
            .and_then(|l| self.layout.find_leaf(l))
            .and_then(|l| l.active_tab())
            .and_then(|t| {
                if let Tab::Terminal(m) = t {
                    self.terms.get(&m).and_then(|e| e.read(cx).pane.cwd.clone())
                } else {
                    None
                }
            })
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.root.clone()));
        self.ensure_term_cwd(n, &cwd, cx);
        let tab = Tab::Terminal(n);
        match self.terminal_leaf() {
            Some(l) => self.add_tab_near(tab, Some(l)),
            None => {
                let new_id = self.alloc_id();
                let old = std::mem::replace(&mut self.layout, Node::leaf(new_id, vec![tab.clone()]));
                self.layout = Node {
                    id: self.alloc_id(),
                    kind: NodeKind::Split { dir: Dir::Col, ratio: 0.7, a: Box::new(old), b: Box::new(self.layout.clone()) },
                };
                self.focus_tab(&tab);
            }
        }
        self.focus_term = Some(n);
        cx.notify();
    }

    /// Cmd+T outside the terminal: a new editor tab with an empty, unnamed
    /// buffer. The buffer lives behind a pseudo-path (`untitled`,
    /// `untitled-2`, …) under the workspace root so it flows through the
    /// same tab/doc machinery as real files; saving names it for real.
    fn new_untitled(&mut self, cx: &mut Context<Self>) {
        let taken = |p: &Path| p.exists() || self.docs.contains_key(p);
        let mut n = 1usize;
        let path = loop {
            let name = if n == 1 { "untitled".to_string() } else { format!("untitled-{n}") };
            let p = self.root.join(name);
            if !taken(&p) {
                break p;
            }
            n += 1;
        };
        self.ensure_editor(&path, cx);
        let tab = Tab::Editor(path.clone());
        if !self.focus_tab(&tab) {
            match self.editor_leaf() {
                Some(l) => self.add_tab_near(tab, Some(l)),
                None => {
                    let new_id = self.alloc_id();
                    let old = std::mem::replace(&mut self.layout, Node::leaf(new_id, vec![tab.clone()]));
                    self.layout = Node {
                        id: self.alloc_id(),
                        kind: NodeKind::Split { dir: Dir::Col, ratio: 0.7, a: Box::new(self.layout.clone()), b: Box::new(old) },
                    };
                    self.focus_tab(&tab);
                }
            }
        }
        self.active_doc = Some(path.clone());
        self.focus_editor = Some(path);
        cx.notify();
    }

    /// Cmd+<number>: focus the nth tab — terminal tabs when a terminal pane
    /// holds focus, otherwise the tabs of the focused group (falling back to
    /// the first group). Out-of-range indices are a no-op.
    fn activate_tab_by_number(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let term_focused = self.terms.values().any(|e| e.read(cx).focus_handle.is_focused(window));
        let leaf_id = if term_focused {
            self.terminal_leaf()
        } else {
            self.focused_leaf.or_else(|| Some(self.layout.first_leaf()))
        };
        let Some(leaf) = leaf_id.and_then(|id| self.layout.find_leaf(id)) else { return };
        let NodeKind::Leaf { tabs, .. } = &leaf.kind else { return };
        let tab = if term_focused {
            tabs.iter().filter(|t| matches!(t, Tab::Terminal(_))).nth(i).cloned()
        } else {
            tabs.get(i).cloned()
        };
        let Some(tab) = tab else { return };
        self.focus_tab(&tab);
        match &tab {
            Tab::Editor(p) => {
                self.active_doc = Some(p.clone());
                self.focus_editor = Some(p.clone());
            }
            Tab::Terminal(n) => self.focus_term = Some(*n),
            Tab::Review => self.focus_review(cx),
            _ => {}
        }
        cx.notify();
    }

    fn panel_visible(&self) -> bool {
        self.terminal_leaf().is_some()
    }

    /// Cmd+J: hide the terminal panel (shells keep running) or bring it back.
    fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        if self.panel_visible() {
            let tabs: Vec<Tab> = self.all_tabs().into_iter().filter(|(_, t)| matches!(t, Tab::Terminal(_))).map(|(_, t)| t).collect();
            for t in &tabs {
                self.layout.remove_tab(t);
            }
            self.hidden_panel = tabs;
            // Back to what the editor area shows: the active file, or the tab
            // in front of it (Search Results, the review), without switching.
            let want = self.active_doc.clone().map(Tab::Editor);
            if let Some(t) = self.layout.focus_target(want.as_ref(), None) {
                self.focus_tab(&t);
                self.request_focus(&t, cx);
            }
        } else if self.hidden_panel.is_empty() {
            self.new_terminal(cx);
            return;
        } else {
            let tabs = std::mem::take(&mut self.hidden_panel);
            let first = tabs[0].clone();
            let new_id = self.alloc_id();
            let old = std::mem::replace(&mut self.layout, Node::leaf(new_id, tabs));
            self.layout = Node {
                id: self.alloc_id(),
                kind: NodeKind::Split { dir: Dir::Col, ratio: 0.7, a: Box::new(old), b: Box::new(self.layout.clone()) },
            };
            self.focus_tab(&first);
            if let Tab::Terminal(n) = first {
                self.focus_term = Some(n);
            }
        }
        cx.notify();
    }

    fn focus_terminal(&mut self, cx: &mut Context<Self>) {
        if !self.hidden_panel.is_empty() {
            self.toggle_panel(cx);
            return;
        }
        let t = self.all_tabs().into_iter().find_map(|(_, tab)| if let Tab::Terminal(n) = tab { Some(n) } else { None });
        match t {
            Some(n) => {
                self.focus_tab(&Tab::Terminal(n));
                self.focus_term = Some(n);
            }
            None => self.new_terminal(cx),
        }
        cx.notify();
    }

    /// Saves the buffer at `path`; true if it was written. A tab that was
    /// never saved (Cmd+T) has no name yet: this asks for one instead.
    fn save(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(entity) = self.docs.get(path).cloned() else { return false };
        if is_untitled_path(path) && !path.exists() {
            self.palette.show_save_as(path.to_path_buf(), self.root.clone(), cx);
            cx.notify();
            return false;
        }
        let result = entity.update(cx, |v, cx| {
            let r = v.doc.save();
            cx.notify();
            r
        });
        match result {
            Ok(()) => {
                let rel = entity.read(cx).doc.rel.clone();
                let syms = doc_symbols(&entity.read(cx).doc);
                self.index.replace_file(&rel, syms);
                self.set_status(format!("Saved {rel}"));
                self.review.file_saved();
                if !self.files.iter().any(|f| *f == rel) {
                    let mut f = (*self.files).clone();
                    f.push(rel);
                    f.sort_by_key(|a| a.to_lowercase());
                    self.files = Arc::new(f);
                    self.tree.set_files(self.files.clone());
                }
            }
            Err(e) => {
                self.set_status(format!("Save failed: {e}"));
                cx.notify();
                return false;
            }
        }
        cx.notify();
        true
    }

    /// Give the never-saved buffer at `old` the name `new` and write it: the
    /// tab, its history entries and the buffer itself (whose language now
    /// follows the new extension) move to the new path.
    fn save_untitled_as(&mut self, old: &Path, new: PathBuf, cx: &mut Context<Self>) {
        let Some(entity) = self.docs.remove(old) else { return };
        let rel = new.strip_prefix(&self.root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        entity.update(cx, |v, cx| {
            v.doc.rename(new.clone(), rel);
            cx.notify();
        });
        self.docs.insert(new.clone(), entity);
        self.layout.retarget_tab(&Tab::Editor(old.to_path_buf()), Tab::Editor(new.clone()));
        for loc in self.back.iter_mut().chain(self.fwd.iter_mut()) {
            if loc.path == old {
                loc.path = new.clone();
            }
        }
        for p in [&mut self.active_doc, &mut self.focus_editor] {
            if p.as_deref() == Some(old) {
                *p = Some(new.clone());
            }
        }
        if matches!(&self.last_focused, Some(LastFocus::Editor(p)) if p == old) {
            self.last_focused = Some(LastFocus::Editor(new.clone()));
        }
        self.save(&new, cx);
        self.focus_editor = Some(new);
        cx.notify();
    }

    /// Switch the active markdown tab between its source and its rendered
    /// view, keeping the reading position: the view opens at the block
    /// holding the caret, and the source comes back at the top block's line.
    fn toggle_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.active_doc.clone().filter(|p| crate::markdown::is_markdown(p)) else {
            self.status = Some(("Markdown preview: open a .md file first".into(), Instant::now()));
            cx.notify();
            return;
        };
        let Some(e) = self.docs.get(&p).cloned() else { return };
        let syntax = self.syntax.clone();
        let (dark, bg) = (self.theme.dark, css_hex(self.theme.side));
        let pv = self.md.entry(p.clone()).or_default();
        if pv.on {
            let line = pv.source_line();
            pv.on = false;
            e.update(cx, |v, cx| {
                v.doc.goto(line, 0);
                cx.notify();
            });
        } else {
            let doc = &e.read(cx).doc;
            let line = doc.rope.char_to_line(doc.cursor.min(doc.rope.len_chars()));
            pv.refresh(doc.version, || doc.rope.to_string(), &syntax, dark, &bg);
            pv.on = true;
            pv.caret_line = Some(line);
            pv.show_block(crate::markdown::block_at_line(&pv.blocks, line));
        }
        self.focus_editor = Some(p);
        cx.notify();
    }

    fn markdown_element(&mut self, p: &Path, cx: &mut Context<Self>) -> AnyElement {
        let e = self.ensure_editor(p, cx);
        let syntax = self.syntax.clone();
        let (dark, bg) = (self.theme.dark, css_hex(self.theme.side));
        let pv = self.md.entry(p.to_path_buf()).or_default();
        {
            let doc = &e.read(cx).doc;
            pv.refresh(doc.version, || doc.rope.to_string(), &syntax, dark, &bg);
        }
        let app = cx.entity();
        let (a1, a2) = (app.clone(), app);
        let (p1, p2) = (p.to_path_buf(), p.to_path_buf());
        let ctx = crate::markdown::Ctx {
            th: self.theme.clone(),
            font_size: self.settings.font_size,
            path: p.to_path_buf(),
            on_link: std::rc::Rc::new(move |dest, _w, cx| {
                let _ = a1.update(cx, |a, cx| a.follow_markdown_link(&p1, &dest, cx));
            }),
            on_source: std::rc::Rc::new(move |line, _w, cx| {
                let _ = a2.update(cx, |a, cx| a.markdown_source_at(&p2, line, cx));
            }),
        };
        let focus = e.read(cx).focus_handle.clone();
        crate::markdown::element(self.md.get(p).unwrap(), ctx, &focus)
    }

    /// Double-click in the rendered view: back to the source, at that block.
    fn markdown_source_at(&mut self, p: &Path, line: usize, cx: &mut Context<Self>) {
        if let Some(pv) = self.md.get_mut(p) {
            pv.on = false;
        }
        if let Some(e) = self.docs.get(p).cloned() {
            e.update(cx, |v, cx| {
                v.doc.goto(line, 0);
                cx.notify();
            });
        }
        self.focus_editor = Some(p.to_path_buf());
        cx.notify();
    }

    fn follow_markdown_link(&mut self, from: &Path, dest: &str, cx: &mut Context<Self>) {
        use crate::markdown::Target;
        match crate::markdown::link_target(dest, from) {
            Target::Url(u) => cx.open_url(&u),
            Target::Anchor(a) => {
                if let Some(pv) = self.md.get(from)
                    && let Some(i) = pv.heading(&a)
                {
                    pv.show_block(i);
                }
            }
            Target::File(f, anchor) => {
                if !f.is_file() {
                    self.status = Some((format!("No such file: {}", self.rel(&f)), Instant::now()));
                } else {
                    self.open(&f, None, 0, true, cx);
                    // A markdown file opens rendered too, at the anchor if any.
                    if crate::markdown::is_markdown(&f) {
                        let e = self.ensure_editor(&f, cx);
                        let syntax = self.syntax.clone();
                        let (dark, bg) = (self.theme.dark, css_hex(self.theme.side));
                        let pv = self.md.entry(f.clone()).or_default();
                        let doc = &e.read(cx).doc;
                        pv.refresh(doc.version, || doc.rope.to_string(), &syntax, dark, &bg);
                        pv.on = true;
                        pv.caret_line = None;
                        if let Some(i) = anchor.and_then(|a| pv.heading(&a)) {
                            pv.show_block(i);
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    fn save_all(&mut self, cx: &mut Context<Self>) {
        let dirty: Vec<PathBuf> = self
            .docs
            .iter()
            .filter(|(_, e)| e.read(cx).doc.dirty())
            .map(|(p, _)| p.clone())
            .collect();
        // Never-saved tabs need a name each; Save All leaves them to Save.
        for p in dirty.into_iter().filter(|p| !(is_untitled_path(p) && !p.exists())) {
            self.save(&p, cx);
        }
    }

    fn forget_tab(&mut self, tab: &Tab) {
        match tab {
            Tab::Editor(p) => {
                self.docs.remove(p);
                self.md.remove(p);
                if self.active_doc.as_ref() == Some(p) {
                    self.active_doc = self.all_tabs().into_iter().find_map(|(_, t)| if let Tab::Editor(p) = t { Some(p) } else { None });
                }
            }
            Tab::Terminal(n) => {
                self.terms.remove(n);
                self.term_errors.remove(n);
            }
            _ => {}
        }
    }

    fn set_font(&mut self, size: f32, cx: &mut Context<Self>) {
        self.settings.font_size = size.clamp(9.0, 32.0);
        self.save_settings();
        cx.notify();
    }

    fn set_nav_side(&mut self, left: bool, cx: &mut Context<Self>) {
        if self.settings.nav_left == left {
            return;
        }
        self.settings.nav_left = left;
        self.save_settings();
        cx.notify();
    }

    fn save_settings(&self) {
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("settings.json"), serde_json::to_string_pretty(&self.settings).unwrap_or_default());
    }

    fn set_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        self.settings.theme = name.to_string();
        self.syntax = Syntax::new(name);
        self.theme = Theme::for_background(self.syntax.background());
        for entity in self.docs.values() {
            let _ = entity.update(cx, |v, cx| {
                v.doc.hl.reset();
                cx.notify();
            });
        }
        self.review = Review::new(&self.root, None, self.syntax.clone(), cx);
        self.base_synced = false;
        let th = self.theme.clone();
        self.palette.style_input(&th, cx);
        self.search.style_input(&th, cx);
        self.review.style_base_input(&th, cx);
        for entity in self.docs.values() {
            let th2 = th.clone();
            let _ = entity.update(cx, |v, cx| v.style_find_inputs(&th2, cx));
        }
        self.save_settings();
        self.set_status(format!("Color theme: {name}"));
        cx.notify();
    }

    fn run_command(&mut self, name: &str, cx: &mut Context<Self>) {
        match name {
            "Go to File" => self.open_palette("", cx),
            "Go to Symbol in Workspace" => self.open_palette("#", cx),
            "Go to Symbol in Editor" => self.open_file_symbols(cx),
            "Go to Line" => self.open_goto_line(cx),
            "Go to Definition" | "Find References" => {
                let w = self.active_doc.as_ref().and_then(|p| self.docs.get(p)).and_then(|e| e.read(cx).doc.word_string_at(e.read(cx).doc.cursor));
                if let Some(w) = w {
                    if name == "Go to Definition" {
                        self.goto_definition(&w, cx);
                    } else {
                        self.find_references(&w, cx);
                    }
                }
            }
            "Go Back" => self.go_history(true, cx),
            "Go Forward" => self.go_history(false, cx),
            "Search: Find in Files" => self.focus_search(cx),
            "View: Show Files" => self.show_view(View::Explorer),
            "View: Show Changes" => self.show_view(View::Scm),
            "View: Toggle Navigator" => self.nav_visible = !self.nav_visible,
            "View: Dock Navigator Left" => self.set_nav_side(true, cx),
            "View: Dock Navigator Right" => self.set_nav_side(false, cx),
            "View: Toggle Terminal Panel" => self.toggle_panel(cx),
            "Markdown: Toggle Preview" => self.toggle_markdown(cx),
            "View: Toggle Minimap" => {
                self.settings.minimap = !self.settings.minimap;
                self.save_settings();
            }
            "View: Show Outline" => self.show_view(View::Outline),
            "Terminal: New Terminal" => self.new_terminal(cx),
            "Terminal: Focus Terminal" => self.focus_terminal(cx),
            "Terminal: Toggle Copy on Select" => {
                self.settings.copy_on_select = !self.settings.copy_on_select;
                self.save_settings();
                self.set_status(if self.settings.copy_on_select {
                    "Terminal copy-on-select on"
                } else {
                    "Terminal copy-on-select off"
                });
            }
            "Review: Open Changes" => self.show_review(cx),
            "File: Save" => {
                if let Some(p) = self.active_doc.clone() {
                    self.save(&p, cx);
                }
            }
            "File: Save All" => self.save_all(cx),
            "File: New Untitled Tab" => self.new_untitled(cx),
            "View: Close Editor" => {
                if let Some(leaf) = self.focused_leaf {
                    if let Some(t) = self.layout.find_leaf(leaf).and_then(|l| l.active_tab()) {
                        self.close_tab_cx(&t, cx);
                    }
                } else if let Some(p) = self.active_doc.clone() {
                    self.close_tab_cx(&Tab::Editor(p), cx);
                }
            }
            "Symbols: Reindex Workspace" => self.reindex(),
            "Git: Refresh" => self.review.refresh(),
            "View: Zoom In (editor font)" => self.set_font(self.settings.font_size + 1.0, cx),
            "View: Zoom Out (editor font)" => self.set_font(self.settings.font_size - 1.0, cx),
            "View: Reset Zoom" => self.set_font(13.5, cx),
            "View: Reset Layout" => self.reset_layout(cx),
            "File: New Window" => self.new_window(cx),
            "File: Open Folder…" => self.prompt_open_folder(cx),
            "Shell Command: Install 'slate' Command in PATH" => match crate::platform::install_cli() {
                Ok(p) => self.set_status(format!("Installed {} — run `slate .` in any folder", p.display())),
                Err(e) => self.set_status(format!("Couldn't install shell command: {e}")),
            },
            "Preferences: Next Color Theme" => {
                let names = Syntax::theme_names();
                let i = names.iter().position(|n| *n == self.settings.theme).map(|i| (i + 1) % names.len()).unwrap_or(0);
                let n = names[i].clone();
                self.set_theme(&n, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn close_tab_cx(&mut self, tab: &Tab, cx: &mut Context<Self>) {
        if let Tab::Editor(p) = tab
            && let Some(e) = self.docs.get(p)
            && e.read(cx).doc.dirty()
        {
            self.confirm_close = Some(p.clone());
            cx.notify();
            return;
        }
        // Closing a terminal tab: remember the nearest sibling terminal so
        // focus lands there instead of bouncing back to the editor.
        let focus_sibling = if let Tab::Terminal(n) = tab {
            let is_other_term = |t: &Tab| matches!(t, Tab::Terminal(m) if *m != *n);
            let mut pick: Option<Tab> = None;
            if let Some(leaf_id) = self.layout.leaf_of_tab(tab)
                && let Some(NodeKind::Leaf { tabs, .. }) = self.layout.find_leaf(leaf_id).map(|l| &l.kind)
                && let Some(i) = tabs.iter().position(|t| t == tab)
            {
                // nearest sibling in the tab strip: first after, else first before
                pick = tabs[i + 1..].iter().find(|t| is_other_term(t)).cloned()
                    .or_else(|| tabs[..i].iter().rev().find(|t| is_other_term(t)).cloned());
            }
            pick.or_else(|| self.all_tabs().into_iter().find_map(|(_, t)| is_other_term(&t).then_some(t)))
        } else {
            None
        };
        self.layout.remove_tab(tab);
        self.hidden_panel.retain(|t| t != tab);
        self.forget_tab(tab);
        if let Some(Tab::Terminal(m)) = focus_sibling {
            self.focus_term = Some(m);
        }
        cx.notify();
    }

    fn reset_layout(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<Tab> = self.all_tabs().into_iter().filter(|(_, t)| matches!(t, Tab::Editor(_) | Tab::Review)).map(|(_, t)| t).collect();
        // Consistent with the default layout: the terminal panel starts hidden
        // (existing shells are kept and come back with ⌘J; none are created).
        let mut terms: Vec<Tab> = self.all_tabs().into_iter().filter(|(_, t)| matches!(t, Tab::Terminal(_))).map(|(_, t)| t).collect();
        terms.extend(self.hidden_panel.iter().cloned());
        self.hidden_panel = terms;
        let a_id = self.alloc_id();
        self.layout = Node::leaf(a_id, if editors.is_empty() { vec![Tab::Welcome] } else { editors });
        if let Some(p) = self.active_doc.clone() {
            self.focus_tab(&Tab::Editor(p));
        }
        cx.notify();
    }

    fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open Folder".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                for p in paths {
                    let _ = this.update(cx, |a, cx| a.open_folder_path(&p, cx));
                }
            }
        })
        .detach();
    }

    fn prompt_open_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open File".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                for p in paths {
                    let _ = this.update(cx, |a, cx| a.open_in_new_window(&p, cx));
                }
            }
        })
        .detach();
    }

    /// File: New Window (⌘⇧N): a fresh empty window; the user picks a file or folder there.
    fn new_window(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = crate::platform::open_new_window() {
            self.set_status(format!("Couldn't open a new window: {e}"));
        }
        cx.notify();
    }

    fn open_folder_path(&mut self, dir: &Path, cx: &mut Context<Self>) {
        self.open_in_new_window(dir, cx);
    }

    fn open_in_new_window(&mut self, path: &Path, cx: &mut Context<Self>) {
        match crate::platform::open_window(path) {
            Ok(()) if self.no_folder => {
                self.allow_quit = true;
                close_self_window(self, cx);
            }
            Ok(()) => {}
            Err(e) => self.set_status(format!("Couldn't open {}: {e}", path.display())),
        }
        cx.notify();
    }

    fn open_palette(&mut self, prefix: &str, cx: &mut Context<Self>) {
        if self.last_files_reload.elapsed() > Duration::from_secs(2) && self.files_rx.is_none() {
            self.last_files_reload = Instant::now();
            self.reload_files();
        }
        if prefix == "#" && self.index_rx.is_none() && self.index_started.elapsed() > Duration::from_secs(15) {
            self.reindex();
        }
        self.palette.show_with(prefix, cx);
        cx.notify();
    }

    fn open_file_symbols(&mut self, cx: &mut Context<Self>) {
        let syms = self
            .active_doc
            .as_ref()
            .and_then(|p| self.docs.get(p).cloned())
            .map(|e| e.update(cx, |v, _| v.doc.symbols()))
            .map(|a| (*a).clone())
            .unwrap_or_default();
        self.palette.file_syms = syms;
        self.palette.show_with("@", cx);
        cx.notify();
    }

    fn open_goto_line(&mut self, cx: &mut Context<Self>) {
        self.palette.line_count = self.active_doc.as_ref().and_then(|p| self.docs.get(p)).map(|e| e.read(cx).doc.rope.len_lines()).unwrap_or(0);
        self.palette.show_with(":", cx);
        cx.notify();
    }

    fn focus_search(&mut self, cx: &mut Context<Self>) {
        let sel = self.active_doc.as_ref().and_then(|p| self.docs.get(p)).and_then(|e| e.read(cx).doc.selected_text()).filter(|s| !s.contains('\n'));
        if let Some(s) = sel {
            self.search.set_query(&s, cx);
        }
        self.search.focus_pending = true;
        self.open_search_tab(cx);
        cx.notify();
    }

    /// Global search lives in its own editor tab (a Sublime-style Find
    /// Results buffer) rather than the navigator sidebar.
    fn open_search_tab(&mut self, cx: &mut Context<Self>) {
        if !self.focus_tab(&Tab::SearchResults) {
            let leaf = self.editor_leaf();
            self.add_tab_near(Tab::SearchResults, leaf);
        }
        cx.notify();
    }

    fn show_review(&mut self, cx: &mut Context<Self>) {
        if !self.focus_tab(&Tab::Review) {
            let leaf = self.editor_leaf();
            self.add_tab_near(Tab::Review, leaf);
        }
        self.focus_review(cx);
        cx.notify();
    }

    /// Put the keyboard on the review pane. `render` does it: this is often
    /// called from the window's own event handlers (where the window can't
    /// be updated), and the pane may not be in the tree yet.
    fn focus_review(&mut self, cx: &mut Context<Self>) {
        self.focus_review = Some((None, 10));
        cx.notify();
    }

    pub fn apply_review_base(&mut self, cx: &mut Context<Self>) {
        self.review.apply_base(cx);
        self.base_synced = false;
        cx.notify();
    }

    pub fn review_title_action(&mut self, salt: u32, i: usize, cx: &mut Context<Self>) {
        if salt == 1 {
            match i {
                0 => {
                    if let Some(first) = self.review.first_entry() {
                        self.apply_review_action(ReviewAction::OpenDiff(first), cx);
                    }
                }
                1 => self.review.toggle_all_dirs(),
                2 => self.review.refresh(),
                _ => {}
            }
        }
        cx.notify();
    }

    pub fn handle_panel_action(&mut self, action: PanelAction, cx: &mut Context<Self>) {
        match action {
            PanelAction::Open { path, line, col } => self.open(&path, line, col, true, cx),
        }
    }

    pub fn apply_review_action(&mut self, action: ReviewAction, cx: &mut Context<Self>) {
        match action {
            ReviewAction::OpenDiff(i) => {
                self.review.open(i, false);
                // A file always opens as its diff; `i` switches to editing it.
                self.review.editing = false;
                self.show_review(cx);
            }
            ReviewAction::OpenInEditor { rel, line } => {
                let top = self.review.repo.as_ref().map(|r| r.top.clone()).unwrap_or_else(|| self.root.clone());
                self.open(&top.join(rel), Some(line), 0, true, cx);
            }
        }
        cx.notify();
    }

    pub fn palette_choose_at(&mut self, i: usize, cx: &mut Context<Self>) {
        self.palette.selected = i;
        self.palette_choose_selected(cx);
    }

    pub fn palette_choose_selected(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.palette.chosen() else { return };
        if matches!(target, Target::SaveAs(_, None)) {
            return; // the name typed is not usable yet: the prompt says why
        }
        self.palette.close();
        match target {
            Target::SaveAs(doc, Some(to)) => self.save_untitled_as(&doc, to, cx),
            Target::SaveAs(_, None) => {}
            Target::File(f) => self.open(&self.root.join(f), None, 0, true, cx),
            Target::FileLine(f, l) => self.open(&self.root.join(f), Some(l), 0, true, cx),
            Target::Sym(s) => self.open(&self.root.join(&*s.path), Some(s.line as usize), s.col as usize, true, cx),
            Target::Line(l) => {
                if let Some(p) = self.active_doc.clone() {
                    self.open(&p, Some(l), 0, true, cx);
                }
            }
            Target::Cmd(i) => {
                if let Some(&name) = COMMANDS.get(i) {
                    self.run_command(name, cx);
                }
            }
        }
        cx.notify();
    }

    fn persist_layout(&mut self, force: bool) {
        if !force && self.last_save_check.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.last_save_check = Instant::now();
        let Ok(s) = serde_json::to_string(&self.layout) else { return };
        if s != self.last_layout {
            if let Some(dir) = self.layout_file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&self.layout_file, &s);
            self.last_layout = s;
        }
    }

    /// Window-close gate for main.rs (returns false to veto the close).
    pub fn request_close_pub(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.request_close(window, cx)
    }

    /// Window-close gate: returns false to veto the close (unsaved changes).
    fn request_close(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.allow_quit {
            return true;
        }
        let any_dirty = self.docs.values().any(|e| e.read(cx).doc.dirty());
        if any_dirty {
            self.confirm_quit = true;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.request_close(window, cx) {
            return;
        }
        window.remove_window();
    }

    // ── menus ─────────────────────────────────────────────────────────────────────

    fn open_menu(&mut self, pos: Point<Pixels>, items: Vec<(String, MenuAction)>, height: Option<f32>, cx: &mut Context<Self>) {
        self.menu = Some(MenuState { pos, items, height, sel: None });
        cx.notify();
    }

    /// A key pressed while a menu is open. Returns true if the menu used it.
    fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.menu.as_mut() else { return false };
        match key {
            "escape" => self.menu = None,
            "up" | "down" => {
                let labels: Vec<&str> = menu.items.iter().map(|(l, _)| l.as_str()).collect();
                menu.sel = menu_step(&labels, menu.sel, key == "down");
            }
            "enter" => match menu.sel.and_then(|i| menu.items.get(i)).map(|(_, a)| a.clone()) {
                Some(act) => self.apply_menu(act, cx),
                None => return true,
            },
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Right-click on a file tree row (`rel` to the workspace root).
    pub fn open_tree_menu(&mut self, rel: String, is_dir: bool, expanded: bool, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let abs = self.root.join(&rel);
        let items = tree_menu_items(&abs, &rel, is_dir, expanded);
        self.open_menu(pos, items, None, cx);
    }

    /// The editor's right-click menu for the file at `path`.
    fn editor_menu_items(&self, path: &Path, cx: &GpuiApp) -> Vec<(String, MenuAction)> {
        use crate::editor::{EdCopy, EdCut, EdFindRefs, EdGotoDef, EdMenu, EdPaste, EdSelectAll, EdToggleComment};
        let read_only = self.docs.get(path).is_some_and(|e| e.read(cx).doc.read_only);
        let defs = keymap(MAC).1;
        let item = |label: &str, action: &dyn gpui::Action, cmd: EdMenu| (format!("{label}   {}", editor_shortcut(&defs, action)), MenuAction::Editor(path.to_path_buf(), cmd));
        let sep = || (MENU_SEP.to_string(), MenuAction::HidePanel);
        let mut v = vec![];
        if !read_only {
            v.push(item("Cut", &EdCut, EdMenu::Cut));
        }
        v.push(item("Copy", &EdCopy, EdMenu::Copy));
        if !read_only {
            v.push(item("Paste", &EdPaste, EdMenu::Paste));
        }
        v.push(sep());
        v.push(item("Go to Definition", &EdGotoDef, EdMenu::GotoDef));
        v.push(item("Find References", &EdFindRefs, EdMenu::FindRefs));
        v.push(sep());
        if !read_only {
            v.push(item("Toggle Comment", &EdToggleComment, EdMenu::ToggleComment));
        }
        v.push(item("Select All", &EdSelectAll, EdMenu::SelectAll));
        v
    }

    fn group_menu_items(&self, leaf_id: u64) -> Vec<(String, MenuAction)> {
        let active = self.layout.find_leaf(leaf_id).and_then(|l| l.active_tab());
        match active {
            Some(Tab::Terminal(n)) => vec![
                ("Split Terminal".into(), MenuAction::SplitTerminal(leaf_id)),
                ("Kill Terminal".into(), MenuAction::KillTerminal(n)),
                ("—".into(), MenuAction::HidePanel),
                (format!("Hide Terminal Panel   {}", shortcut("View: Toggle Terminal Panel")), MenuAction::HidePanel),
            ],
            Some(active) => {
                let mut v = vec![
                    ("Split Right".into(), MenuAction::SplitRight(leaf_id)),
                    ("Split Down".into(), MenuAction::SplitDown(leaf_id)),
                    ("—".into(), MenuAction::HidePanel),
                    ("Close Others".into(), MenuAction::CloseOthers(leaf_id)),
                    ("Close All".into(), MenuAction::CloseAll(leaf_id)),
                ];
                if let Tab::Editor(p) = active {
                    v.push(("Reveal in Files".into(), MenuAction::Reveal(p.clone())));
                }
                v
            }
            None => vec![],
        }
    }

    fn tab_menu_items(&self, tab: &Tab, leaf_id: u64) -> Vec<(String, MenuAction)> {
        let mut v = vec![];
        if let Tab::Editor(p) = tab {
            v.push(("Copy Path".into(), MenuAction::CopyPath(p.clone())));
            v.push(("Copy Relative Path".into(), MenuAction::CopyRel(p.clone())));
            v.push(("Reveal in Files".into(), MenuAction::Reveal(p.clone())));
            v.push(("—".into(), MenuAction::HidePanel));
        }
        v.push(("Split Right".into(), MenuAction::SplitRight(leaf_id)));
        v.push(("Close Others".into(), MenuAction::CloseOthers(leaf_id)));
        v
    }

    fn settings_menu_items(&self) -> Vec<(String, MenuAction)> {
        let mut v = vec![
            (format!("Command Palette…   {}", shortcut("Commands")), MenuAction::Palette),
            ("—".into(), MenuAction::HidePanel),
        ];
        for n in Syntax::theme_names() {
            let mark = if n == self.settings.theme { "✓ " } else { "  " };
            v.push((format!("{mark}{n}"), MenuAction::SetTheme(n)));
        }
        v.push(("—".into(), MenuAction::HidePanel));
        v.push((format!("Hide Navigator   {}", shortcut("View: Toggle Navigator")), MenuAction::HideNav));
        v.push((
            if self.settings.nav_left { "Dock Navigator Right".into() } else { "Dock Navigator Left".into() },
            if self.settings.nav_left { MenuAction::DockNavRight } else { MenuAction::DockNavLeft },
        ));
        v.push((
            format!("{} Terminal Panel   {}", if self.panel_visible() { "Hide" } else { "Show" }, shortcut("View: Toggle Terminal Panel")),
            MenuAction::TogglePanel,
        ));
        v.push((if self.settings.minimap { "Hide Minimap".into() } else { "Show Minimap".into() }, MenuAction::ToggleMinimap));
        v.push(("—".into(), MenuAction::HidePanel));
        v.push((format!("Zoom In   {}", shortcut("View: Zoom In (editor font)")), MenuAction::ZoomIn));
        v.push((format!("Zoom Out   {}", shortcut("View: Zoom Out (editor font)")), MenuAction::ZoomOut));
        v.push(("Reset Layout".into(), MenuAction::ResetLayout));
        v
    }

    pub fn open_review_file_menu(&mut self, i: usize, rel: String, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let seen = self.review.is_viewed(i);
        let items = vec![
            ("Open Changes".into(), MenuAction::OpenDiff(i)),
            ("Open File".into(), MenuAction::OpenInEditor { rel: rel.clone(), line: 0 }),
            (if seen { "Mark as Not Viewed".into() } else { "Mark as Viewed".into() }, MenuAction::ToggleViewed(i)),
            ("—".into(), MenuAction::HidePanel),
            ("Revert File".into(), MenuAction::RevertFile(i)),
        ];
        let _ = rel;
        self.open_menu(pos, items, None, cx);
    }

    /// Right-click in the diff view: revert the change under the cursor, or the whole file.
    fn review_hunk_menu_at(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(cur) = self.review.current else { return };
        let Some(bounds) = self.review.last_bounds else { return };
        let Some(fd) = self.review.current_fd() else { return };
        let line_h = self.review.last_line_h.max(1.0);
        let row = self.review.last_first + ((f32::from(pos.y - bounds.top()) / line_h).floor().max(0.0)) as usize;
        let hunk = (0..fd.hunks.len()).find(|&k| row >= fd.hunks[k] && row <= fd.hunk_ends[k]);
        let mut items = vec![];
        if let Some(k) = hunk {
            items.push(("Revert This Change".into(), MenuAction::RevertHunk(cur, k)));
            items.push(("—".into(), MenuAction::HidePanel));
        }
        items.push(("Revert File".into(), MenuAction::RevertFile(cur)));
        self.open_menu(pos, items, None, cx);
    }

    /// Revert a changed file (or one of its changes) back to the base version.
    fn revert_entry(&mut self, idx: usize, hunk: Option<usize>, cx: &mut Context<Self>) {
        let Some(repo) = self.review.repo.clone() else { return };
        let Some(e) = repo.entries.get(idx) else { return };
        // A partial revert only makes sense for an existing file with base content;
        // anything else falls back to reverting the whole file.
        let res = match hunk {
            Some(k) if matches!(e.status, 'M' | 'T') && !e.binary => diff::revert_hunk(&repo.top, &repo.mb, e, k),
            _ => repo.revert_file(e),
        };
        match res {
            Ok(()) => {
                self.set_status(format!("Reverted {}", e.path));
                self.review.refresh();
            }
            Err(err) => self.set_status(format!("Revert failed: {err}")),
        }
        cx.notify();
    }

    fn apply_menu(&mut self, action: MenuAction, cx: &mut Context<Self>) {
        self.menu = None;
        match action {
            MenuAction::HidePanel => {}
            MenuAction::OpenFile(p) => self.open(&p, None, 0, true, cx),
            MenuAction::OpenToSide(p) => {
                // In a new group to the right of the editor area's current
                // one. A file already open there moves over, unless it is
                // that group's only tab (it can't leave the group empty).
                let tab = Tab::Editor(p.clone());
                let here = self.editor_leaf().unwrap_or_else(|| self.layout.first_leaf());
                let shows_only_welcome = self.layout.find_leaf(here).is_some_and(|l| matches!(&l.kind, NodeKind::Leaf { tabs, .. } if tabs.iter().all(|t| *t == Tab::Welcome)));
                match self.layout.leaf_of_tab(&tab) {
                    _ if shows_only_welcome => self.open(&p, None, 0, true, cx),
                    None => {
                        self.ensure_editor(&p, cx);
                        self.split_leaf_off(tab, here, Dir::Row, cx);
                    }
                    Some(leaf) if self.layout.find_leaf(leaf).is_some_and(|l| matches!(&l.kind, NodeKind::Leaf { tabs, .. } if tabs.len() > 1)) => {
                        self.layout.remove_tab(&tab);
                        let here = self.layout.leaf_of_tab(&tab).or(self.editor_leaf()).unwrap_or_else(|| self.layout.first_leaf());
                        self.split_leaf_off(tab, here, Dir::Row, cx);
                    }
                    Some(_) => {
                        self.focus_tab(&tab);
                    }
                }
                self.active_doc = Some(p.clone());
                self.focus_editor = Some(p);
            }
            MenuAction::TerminalAt(dir) => self.new_terminal_in(Some(dir), cx),
            MenuAction::ToggleFolder(rel) => self.tree.toggle(rel),
            MenuAction::Editor(p, cmd) => {
                if let Some(e) = self.docs.get(&p).cloned() {
                    e.update(cx, |v, cx| v.menu_command(cmd, cx));
                    self.focus_editor = Some(p);
                }
            }
            MenuAction::SplitRight(leaf) => self.split_active_tab(leaf, Dir::Row, cx),
            MenuAction::SplitDown(leaf) => self.split_active_tab(leaf, Dir::Col, cx),
            MenuAction::CloseOthers(leaf) => {
                let keep = self.layout.find_leaf(leaf).and_then(|l| l.active_tab());
                let tabs: Vec<Tab> = self
                    .layout
                    .find_leaf(leaf)
                    .map(|l| match &l.kind {
                        NodeKind::Leaf { tabs, .. } => tabs.iter().filter(|t| Some(*t) != keep.as_ref()).cloned().collect(),
                        _ => vec![],
                    })
                    .unwrap_or_default();
                for t in tabs {
                    self.close_tab_cx(&t, cx);
                }
            }
            MenuAction::CloseAll(leaf) => {
                let tabs: Vec<Tab> = self
                    .layout
                    .find_leaf(leaf)
                    .map(|l| match &l.kind {
                        NodeKind::Leaf { tabs, .. } => tabs.clone(),
                        _ => vec![],
                    })
                    .unwrap_or_default();
                for t in tabs {
                    self.close_tab_cx(&t, cx);
                }
            }
            MenuAction::Reveal(p) => {
                let rel = self.rel(&p);
                self.tree.reveal(&rel);
                self.show_view(View::Explorer);
            }
            MenuAction::CopyPath(p) => cx.write_to_clipboard(ClipboardItem::new_string(p.to_string_lossy().to_string())),
            MenuAction::CopyRel(p) => {
                let r = self.rel(&p);
                cx.write_to_clipboard(ClipboardItem::new_string(r));
            }
            MenuAction::SplitTerminal(leaf) => {
                let n = self.next_term_id();
                self.ensure_term(n, cx);
                let tab = Tab::Terminal(n);
                self.split_leaf_off(tab, leaf, Dir::Row, cx);
                self.focus_term = Some(n);
            }
            MenuAction::KillTerminal(n) => {
                let tab = Tab::Terminal(n);
                self.layout.remove_tab(&tab);
                self.forget_tab(&tab);
            }
            MenuAction::SetTheme(name) => self.set_theme(&name, cx),
            MenuAction::Palette => self.palette.show_with(">", cx),
            MenuAction::ZoomIn => self.set_font(self.settings.font_size + 1.0, cx),
            MenuAction::ZoomOut => self.set_font(self.settings.font_size - 1.0, cx),
            MenuAction::ResetLayout => self.reset_layout(cx),
            MenuAction::TogglePanel => self.toggle_panel(cx),
            MenuAction::HideNav => self.nav_visible = false,
            MenuAction::DockNavLeft => self.set_nav_side(true, cx),
            MenuAction::DockNavRight => self.set_nav_side(false, cx),
            MenuAction::ToggleMinimap => {
                self.settings.minimap = !self.settings.minimap;
                self.save_settings();
            }
            MenuAction::OpenDiff(i) => self.apply_review_action(ReviewAction::OpenDiff(i), cx),
            MenuAction::OpenInEditor { rel, line } => self.apply_review_action(ReviewAction::OpenInEditor { rel, line }, cx),
            MenuAction::ToggleViewed(i) => self.review.toggle_viewed(i),
            MenuAction::RevertFile(i) => self.revert_entry(i, None, cx),
            MenuAction::RevertHunk(i, k) => self.revert_entry(i, Some(k), cx),
        }
        cx.notify();
    }

    fn split_active_tab(&mut self, leaf_id: u64, dir: Dir, cx: &mut Context<Self>) {
        let Some(tab) = self.layout.find_leaf(leaf_id).and_then(|l| l.active_tab()) else { return };
        let count = self
            .layout
            .find_leaf(leaf_id)
            .map(|l| match &l.kind {
                NodeKind::Leaf { tabs, .. } => tabs.len(),
                _ => 0,
            })
            .unwrap_or(0);
        if count < 2 {
            self.set_status("Split Editor needs a second tab in this group");
            cx.notify();
            return;
        }
        self.layout.remove_tab(&tab);
        self.split_leaf_off(tab, leaf_id, dir, cx);
    }

    fn split_leaf_off(&mut self, tab: Tab, leaf_id: u64, dir: Dir, cx: &mut Context<Self>) {
        fn wrap(node: &mut Node, id: u64, dir: Dir, tab: Tab, new_leaf_id: u64, split_id: u64) -> bool {
            if node.id == id && matches!(node.kind, NodeKind::Leaf { .. }) {
                let old_kind = std::mem::replace(&mut node.kind, NodeKind::Leaf { tabs: vec![], active: 0 });
                let old_leaf = Node { id, kind: old_kind };
                node.id = split_id;
                node.kind = NodeKind::Split { dir, ratio: 0.5, a: Box::new(old_leaf), b: Box::new(Node::leaf(new_leaf_id, vec![tab])) };
                true
            } else {
                match &mut node.kind {
                    NodeKind::Split { a, b, .. } => wrap(a, id, dir, tab.clone(), new_leaf_id, split_id) || wrap(b, id, dir, tab, new_leaf_id, split_id),
                    _ => false,
                }
            }
        }
        let new_leaf_id = self.alloc_id();
        let split_id = self.alloc_id();
        wrap(&mut self.layout, leaf_id, dir, tab.clone(), new_leaf_id, split_id);
        self.focus_tab(&tab);
        cx.notify();
    }

    fn drop_tab_on_leaf(&mut self, tab: Tab, leaf_id: u64, cx: &mut Context<Self>) {
        self.dragging_tab = None;
        let edge = self.hover_edge.take().filter(|(id, _)| *id == leaf_id).map(|(_, e)| e);
        // if already in this leaf and no edge split, just activate
        let src_leaf = self.layout.leaf_of_tab(&tab);
        if src_leaf == Some(leaf_id) && edge.is_none() {
            self.focus_tab(&tab);
            cx.notify();
            return;
        }
        match edge {
            None => {
                self.layout.remove_tab(&tab);
                self.add_tab_near(tab, Some(leaf_id));
            }
            Some(e) => {
                if src_leaf == Some(leaf_id) {
                    let count = self.layout.find_leaf(leaf_id).map(|l| match &l.kind { NodeKind::Leaf { tabs, .. } => tabs.len(), _ => 0 }).unwrap_or(0);
                    if count < 2 {
                        self.focus_tab(&tab);
                        cx.notify();
                        return;
                    }
                }
                self.layout.remove_tab(&tab);
                let dir = match e {
                    Edge::Left | Edge::Right => Dir::Row,
                    Edge::Top | Edge::Bottom => Dir::Col,
                };
                // split_leaf_off puts the old leaf first; for Left/Top we want the new tab first.
                self.split_leaf_off(tab.clone(), leaf_id, dir, cx);
                if matches!(e, Edge::Left | Edge::Top) {
                    // swap ratio so the new leaf occupies the first half visually: flip children
                    fn flip(node: &mut Node, id: u64) {
                        match &mut node.kind {
                            NodeKind::Split { a, b, .. } => {
                                if a.id == id || b.id == id {
                                    std::mem::swap(a, b);
                                } else {
                                    flip(a, id);
                                    flip(b, id);
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(src) = self.layout.leaf_of_tab(&tab) {
                        flip(&mut self.layout, src);
                    }
                }
                self.focus_tab(&tab);
            }
        }
        cx.notify();
    }

    fn set_dragging_from_move(&mut self, tab: Tab, pos: Point<Pixels>) {
        self.dragging_tab = Some(tab);
        self.hover_edge = None;
        for (id, bounds) in &self.leaf_bounds {
            if bounds.contains(&pos) {
                let dxl = f32::from(pos.x - bounds.left());
                let dxr = f32::from(bounds.right() - pos.x);
                let dyt = f32::from(pos.y - bounds.top());
                let dyb = f32::from(bounds.bottom() - pos.y);
                let mut best = (f32::MAX, Edge::Left);
                for (d, e) in [(dxl, Edge::Left), (dxr, Edge::Right), (dyt, Edge::Top), (dyb, Edge::Bottom)] {
                    if d < best.0 {
                        best = (d, e);
                    }
                }
                if best.0 < 28.0 {
                    self.hover_edge = Some((*id, best.1));
                }
                break;
            }
        }
    }
}

fn close_self_window(app: &mut AppView, cx: &mut Context<AppView>) {
    // Prefer the view's own window handle over `cx.active_window()` (which maps
    // to NSApp.mainWindow and can be None or a different window).
    let handle = app.own_window.take().or_else(|| cx.active_window());
    if let Some(h) = handle {
        let _ = h.update(cx, |_, window, _| window.remove_window());
    }
}

impl Drop for AppView {
    fn drop(&mut self) {
        self.persist_layout(true);
        // terminal panes shut down via TermPane::drop when the entities drop
    }
}

// ── rendering ───────────────────────────────────────────────────────────────────

fn find_node(node: &Node, id: u64) -> Option<Node> {
    if node.id == id {
        return Some(node.clone());
    }
    match &node.kind {
        NodeKind::Split { a, b, .. } => find_node(a, id).or_else(|| find_node(b, id)),
        _ => None,
    }
}

/// A TabDrag ghost view (the thing GPUI draws under the cursor while dragging).
pub struct TabDragView {
    label: String,
    position: Point<Pixels>,
    th: Theme,
}

impl Render for TabDragView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let sz = size(px(120.), px(28.));
        div()
            .pl(self.position.x - sz.width / 2.0)
            .pt(self.position.y - sz.height / 2.0)
            .child(
                div()
                    .w(sz.width)
                    .h(sz.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(self.th.list_sel)
                    .border_1()
                    .border_color(self.th.border_strong)
                    .text_size(px(12.5))
                    .text_color(self.th.text)
                    .child(self.label.clone()),
            )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum NavAct {
    GoFile,
    RefreshFiles,
    CollapseTree,
    ToggleVars,
}

impl AppView {
    fn bounds_recorder(&self, entity: &Entity<AppView>, id: u64, leaf: bool) -> AnyElement {
        let e = entity.clone();
        canvas(
            move |bounds, _window, cx| {
                let _ = e.update(cx, |a, _| {
                    if leaf {
                        a.leaf_bounds.insert(id, bounds);
                    } else {
                        a.split_bounds.insert(id, bounds);
                    }
                });
            },
            |_, _, _, _| {},
        )
        .size_full()
        .into_any_element()
    }

    /// (icon, label, colour, italic, suffix, dirty) for a tab pill. Editor
    /// labels are ellipsised past ~30 chars so one long file name can't hog
    /// the tab row; unsaved edits are reported separately so the pill can
    /// show a dot in place of the close button.
    fn tab_label(&self, tab: &Tab, active: bool, dupes: &HashSet<String>, cx: &GpuiApp) -> (Option<(char, Col, f32)>, String, Col, bool, Option<(String, Col)>, bool) {
        let th = &self.theme;
        let col = if active { th.text } else { th.faint };
        match tab {
            Tab::Welcome => (Some((icons::SPARKLE, th.accent, 14.0)), "Welcome".into(), col, true, None, false),
            Tab::Review => {
                let t = self.review.title();
                (Some((icons::DIFF, th.git_modified, 14.0)), ellipsize(t.trim_start_matches("Δ "), 30), col, false, Some(("  diff".into(), th.faint)), false)
            }
            Tab::SearchResults => (Some((icons::SEARCH, th.accent, 14.0)), "Search Results".into(), col, false, None, false),
            Tab::Editor(p) => {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let dirty = self.docs.get(p).is_some_and(|e| e.read(cx).doc.dirty());
                let (g, gc) = icons::file_icon(&name);
                let status = self.review.status_of(p);
                let col = match status {
                    Some(s) if active => th.status(s),
                    Some(s) => mul_alpha(th.status(s), 0.7),
                    None => col,
                };
                let dir = if dupes.contains(&name) {
                    let rel = self.rel(p);
                    rel.rsplit_once('/').map(|(d, _)| format!("  {}", d.rsplit('/').next().unwrap_or(d))).unwrap_or_default()
                } else {
                    String::new()
                };
                (Some((g, gc, 15.0)), ellipsize(&name, 30), col, false, (!dir.is_empty()).then_some((dir, th.faint)), dirty)
            }
            Tab::Terminal(n) => {
                let shell = std::env::var("SHELL").ok().and_then(|s| s.rsplit('/').next().map(str::to_string)).unwrap_or_else(|| "terminal".into());
                let (title, exited, bell, busy) = self
                    .terms
                    .get(n)
                    .map(|e| {
                        let p = &e.read(cx).pane;
                        (
                            p.title.clone(),
                            p.exited,
                            p.bell_unseen,
                            p.last_activity.is_some_and(|t| t.elapsed() < TERM_BUSY_FOR),
                        )
                    })
                    .unwrap_or_default();
                let label = if !title.is_empty() && title != "Terminal" {
                    ellipsize(&title, 30)
                } else if *n > 1 {
                    format!("{shell} {n}")
                } else {
                    shell
                };
                let suffix = if exited {
                    Some(("  exited".to_string(), th.red))
                } else if bell {
                    Some(("  ●".to_string(), th.accent))
                } else if busy {
                    Some(("  ●".to_string(), th.green))
                } else {
                    None
                };
                (Some((icons::TERMINAL, col, 14.0)), label, col, false, suffix, false)
            }
        }
    }

    fn node_element(&mut self, id: u64, top_left: u64, top_right: u64, dupes: &HashSet<String>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(node) = find_node(&self.layout, id) else { return div().into_any_element() };
        match node.kind {
            NodeKind::Leaf { tabs, active } => self.leaf_element(id, tabs, active, id == top_left, id == top_right, dupes, window, cx),
            NodeKind::Split { dir, ratio, a, b } => {
                let entity = cx.entity();
                let th = self.theme.clone();
                let (a_id, b_id) = (a.id, b.id);
                let mut container = div().relative().flex().flex_grow(1.).flex_shrink(1.).min_w_0().min_h_0();
                container = container.child(div().absolute().inset_0().child(self.bounds_recorder(&entity, id, false)));
                let wrap = |ratio: f32, child: AnyElement| {
                    div().flex_grow(ratio).flex_shrink(1.).flex_basis(px(0.)).min_w_0().min_h_0().flex().flex_col().child(child)
                };
                let a_el = self.node_element(a_id, top_left, top_right, dupes, window, cx);
                let b_el = self.node_element(b_id, top_left, top_right, dupes, window, cx);
                let e = entity.clone();
                let divider = match dir {
                    Dir::Row => div()
                        .w(px(GAP))
                        .flex_none()
                        .cursor_col_resize()
                        .bg(th.window)
                        .hover(|this| this.bg(th.accent))
                        .on_mouse_down(MouseButton::Left, move |ev, _w, cx| {
                            cx.stop_propagation();
                            let _ = e.update(cx, |a, cx| {
                                if let Some(bounds) = a.split_bounds.get(&id).copied() {
                                    a.dragging_split = Some(DragSplit { id, container: bounds });
                                }
                                let _ = ev;
                                cx.notify();
                            });
                        }),
                    Dir::Col => div()
                        .h(px(GAP))
                        .flex_none()
                        .cursor_row_resize()
                        .bg(th.window)
                        .hover(|this| this.bg(th.accent))
                        .on_mouse_down(MouseButton::Left, move |ev, _w, cx| {
                            cx.stop_propagation();
                            let _ = e.update(cx, |a, cx| {
                                if let Some(bounds) = a.split_bounds.get(&id).copied() {
                                    a.dragging_split = Some(DragSplit { id, container: bounds });
                                }
                                let _ = ev;
                                cx.notify();
                            });
                        }),
                };
                container = match dir {
                    Dir::Row => container.flex_row().child(wrap(ratio, a_el)).child(divider).child(wrap(1.0 - ratio, b_el)),
                    Dir::Col => container.flex_col().child(wrap(ratio, a_el)).child(divider).child(wrap(1.0 - ratio, b_el)),
                };
                container.into_any_element()
            }
        }
    }

    fn leaf_element(&mut self, leaf_id: u64, tabs: Vec<Tab>, active: usize, is_top_left: bool, is_top_right: bool, dupes: &HashSet<String>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = self.theme.clone();
        let entity = cx.entity();
        let active_tab = tabs.get(active).cloned();
        let group_focused = self.focused_leaf == Some(leaf_id);
        let is_term_group = matches!(active_tab, Some(Tab::Terminal(_)));

        // ── tab bar ──
        let mut tabbar = div()
            .relative()
            .h(px(TAB_BAR_H))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, move |ev, window, _cx| {
                if ev.click_count >= 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            });
        // When the navigator is docked on the left it sits under the macOS traffic
        // lights, so this tab bar only reserves room for the back/forward buttons.
        let traffic_here = is_top_left && !(self.nav_visible && self.settings.nav_left);
        if is_top_left {
            tabbar = tabbar.child(div().w(px(if traffic_here { TRAFFIC_W + NAV_BTNS_W } else { NAV_BTNS_W })).flex_none());
            // back/forward (drawn in the inset region)
            let btn_left = if traffic_here { TRAFFIC_W } else { 0.0 };
            let (can_back, can_fwd) = (!self.back.is_empty(), !self.fwd.is_empty());
            let e = entity.clone();
            let th_back = th.clone();
            let back_btn = div()
                .id(("hist-back", leaf_id))
                .w(px(22.))
                .h(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|this| this.bg(th.hover))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| cx.stop_propagation())
                .child(icon_el(icons::ARROW_LEFT, 16.0, if can_back { th.dim } else { mul_alpha(th.faint, 0.4) }))
                .on_click(move |_, _, cx| {
                    let _ = e.update(cx, |a, cx| {
                        if !a.back.is_empty() {
                            a.go_history(true, cx);
                        }
                    });
                })
                .tooltip(move |_, cx| tooltip_any(format!("Go Back ({})", shortcut("Go Back")), th_back.clone(), cx));
            let e = entity.clone();
            let th_fwd = th.clone();
            let fwd_btn = div()
                .id(("hist-fwd", leaf_id))
                .w(px(22.))
                .h(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|this| this.bg(th.hover))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| cx.stop_propagation())
                .child(icon_el(icons::ARROW_RIGHT, 16.0, if can_fwd { th.dim } else { mul_alpha(th.faint, 0.4) }))
                .on_click(move |_, _, cx| {
                    let _ = e.update(cx, |a, cx| {
                        if !a.fwd.is_empty() {
                            a.go_history(false, cx);
                        }
                    });
                })
                .tooltip(move |_, cx| tooltip_any(format!("Go Forward ({})", shortcut("Go Forward")), th_fwd.clone(), cx));
            tabbar = tabbar.child(div().absolute().left(px(btn_left)).top(px((TAB_BAR_H - 22.0) / 2.0)).flex().gap(px(2.)).child(back_btn).child(fwd_btn));
        }

        // The strip scrolls (wheel or trackpad) when tabs don't fit. It follows
        // the active tab, and fades at an edge with tabs hidden past it.
        let strip = self.tab_strips.entry(leaf_id).or_insert_with(|| TabStrip { scroll: gpui::ScrollHandle::new(), shown: None });
        if tab_strip_should_scroll(strip.shown, active, tabs.len()) {
            strip.scroll.scroll_to_item(active);
            strip.shown = Some((active, tabs.len()));
            // The scroll happens during layout; draw once more so the edge
            // fades match where it ends up.
            window.request_animation_frame();
        }
        let scroll = strip.scroll.clone();
        let (hidden_left, hidden_right) = tab_overflow(scroll.bounds(), scroll.bounds_for_item(0), scroll.bounds_for_item(tabs.len().saturating_sub(1)), scroll.offset());
        let mut pills = div().id(("tab-pills-scroll", leaf_id)).w_full().flex().items_center().gap(px(2.)).pl(px(2.)).overflow_x_scroll().track_scroll(&scroll);
        for (i, tab) in tabs.iter().enumerate() {
            let is_active = i == active;
            let (icon, label, col, italic, suffix, dirty) = self.tab_label(tab, is_active, dupes, cx);
            let bg = if is_active {
                if is_term_group {
                    th.side
                } else if group_focused {
                    th.list_sel
                } else {
                    th.hover
                }
            } else {
                gpui::transparent_black()
            };
            let mut pill = div()
                .id(format!("tab-pill-{leaf_id}-{i}"))
                .h(px(PILL_H))
                .mt(px(PILL_TOP))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .px(px(7.))
                .rounded(px(6.))
                .cursor_pointer()
                .bg(bg)
                .hover(|this| this.bg(th.hover));
            if let Some((g, gc, gs)) = icon {
                pill = pill.child(icon_el(g, gs, gc));
            }
            let mut label_el = div().text_size(px(12.5)).text_color(col).min_w_0().truncate().child(label.clone());
            if italic {
                label_el = label_el.italic();
            }
            pill = pill.child(label_el);
            if let Some((suf, sc)) = suffix {
                pill = pill.child(div().text_size(px(12.5)).text_color(sc).flex_none().child(suf));
            }
            // close button
            {
                let e = entity.clone();
                let t = tab.clone();
                pill = pill.child(
                    div()
                        .id(format!("tab-close-{leaf_id}-{i}"))
                        .w(px(16.))
                        .h(px(16.))
                        .flex_none()
                        .ml(px(2.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|this| this.bg(th.border_strong))
                        .child(if dirty {
                            // unsaved edits: a dot where the × sits (still closes)
                            div().w(px(8.)).h(px(8.)).rounded_full().bg(th.accent).into_any_element()
                        } else {
                            icon_el(icons::CLOSE, 11.0, th.faint).into_any_element()
                        })
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = e.update(cx, |a, cx| a.close_tab_cx(&t, cx));
                        }),
                );
            }
            pill = pill.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
            });
            // activate on click
            {
                let e = entity.clone();
                let t = tab.clone();
                pill = pill.on_click(move |_, _, cx| {
                    let _ = e.update(cx, |a, cx| {
                        a.focus_tab(&t);
                        if let Tab::Editor(p) = &t {
                            a.active_doc = Some(p.clone());
                            a.focus_editor = Some(p.clone());
                        } else if let Tab::Terminal(n) = t {
                            a.focus_term = Some(n);
                        } else if t == Tab::Review {
                            a.focus_review(cx);
                        }
                        cx.notify();
                    });
                });
            }
            // right-click menu
            {
                let e = entity.clone();
                let t = tab.clone();
                pill = pill.on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                    cx.stop_propagation();
                    let _ = e.update(cx, |a, cx| {
                        let items = a.tab_menu_items(&t, leaf_id);
                        a.open_menu(ev.position, items, None, cx);
                    });
                });
            }
            // drag to move/split
            {
                let t = tab.clone();
                let th2 = th.clone();
                let drag_label = label.clone();
                pill = pill.on_drag(TabDrag(t.clone()), move |drag: &TabDrag, position, _window, cx| {
                    cx.new(|_| TabDragView {
                        label: match &drag.0 {
                            Tab::Editor(p) => p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                            Tab::Terminal(_) => drag_label.clone(),
                            Tab::Review => "Review".into(),
                            Tab::SearchResults => "Search Results".into(),
                            Tab::Welcome => "Welcome".into(),
                        },
                        position,
                        th: th2.clone(),
                    })
                });
            }
            // tooltip: editor path (none while a menu is open: it would cover
            // the tab's own menu)
            if self.menu.is_some() {
            } else if let Tab::Editor(p) = tab {
                let tip = self.rel(p);
                let th2 = th.clone();
                pill = pill.tooltip(move |_, cx| tooltip_any(tip.clone(), th2.clone(), cx));
            } else if let Tab::Terminal(n) = tab {
                if let Some(e) = self.terms.get(n) {
                    let p = &e.read(cx).pane;
                    let has_title = !p.title.is_empty() && p.title != "Terminal";
                    let tip = match (&p.cwd, has_title) {
                        (Some(cwd), true) => format!("{} — {}", p.title, cwd.display()),
                        (Some(cwd), false) => cwd.display().to_string(),
                        (None, true) => p.title.clone(),
                        (None, false) => String::new(),
                    };
                    if !tip.is_empty() {
                        let th2 = th.clone();
                        pill = pill.tooltip(move |_, cx| tooltip_any(tip.clone(), th2.clone(), cx));
                    }
                }
            }
            pills = pills.child(pill);
        }
        let fade = |left: bool| {
            let (from, to) = (th.window, gpui::transparent_black());
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(28.))
                .when(left, |d| d.left_0())
                .when(!left, |d| d.right_0())
                .bg(gpui::linear_gradient(if left { 90. } else { 270. }, gpui::linear_color_stop(from, 0.), gpui::linear_color_stop(to, 1.)))
        };
        let strip_el = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .child(pills)
            .when(hidden_left, |d| d.child(fade(true)))
            .when(hidden_right, |d| d.child(fade(false)));
        tabbar = tabbar.child(strip_el);

        // right side of the tab bar
        if is_top_right && !self.nav_visible {
            let name = match self.view {
                View::Explorer => "Files",
                View::Scm => "Changes",
                View::Outline => "Outline",
            };
            let e = entity.clone();
            let th2 = th.clone();
            tabbar = tabbar.child(
                div()
                    .id("show-nav-pill")
                    .px(px(8.))
                    .h(px(24.))
                    .flex_none()
                    .mr(px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(th.border)
                    .text_size(px(12.5))
                    .text_color(th.dim)
                    .hover(|this| this.bg(th.hover).text_color(th2.text))
                    .child(icon_el(icons::CHEVRON_LEFT, 13.0, th.faint))
                    .child(name.to_string())
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| {
                            a.nav_visible = true;
                            cx.notify();
                        });
                    })
                    .tooltip(move |_, cx| tooltip_any(format!("Show Navigator ({})", shortcut("View: Toggle Navigator")), th2.clone(), cx)),
            );
        }
        if toolbar_w(active_tab.as_ref()) > 0.0 {
            match &active_tab {
                Some(Tab::Terminal(_)) => {
                    let e = entity.clone();
                    tabbar = tabbar.child(
                        icons::icon_button(("tabbar-new-term", leaf_id), icons::ADD, &format!("New Terminal ({})", shortcut("Terminal: New Terminal")), &th, 24.0, 16.0, false)
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(move |_, _, cx| {
                                let _ = e.update(cx, |a, cx| {
                                    let n = a.next_term_id();
                                    a.ensure_term(n, cx);
                                    a.add_tab_near(Tab::Terminal(n), Some(leaf_id));
                                    a.focus_term = Some(n);
                                    cx.notify();
                                });
                            }),
                    );
                    let e = entity.clone();
                    tabbar = tabbar.child(
                        div()
                            .id(("tabbar-term-menu", leaf_id))
                            .w(px(24.))
                            .h(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|this| this.bg(th.hover))
                            .child(icon_el(icons::ELLIPSIS, 16.0, th.dim))
                            .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                                cx.stop_propagation();
                                let _ = e.update(cx, |a, cx| {
                                    let items = a.group_menu_items(leaf_id);
                                    a.open_menu(ev.position, items, None, cx);
                                });
                            }),
                    );
                }
                Some(t) => {
                    if let Tab::Editor(p) = &t
                        && crate::markdown::is_markdown(p)
                    {
                        let on = self.md.get(p).is_some_and(|m| m.on);
                        let keys = shortcut("Markdown: Toggle Preview");
                        let tip = if on { format!("Show Source ({keys})") } else { format!("Open Preview ({keys})") };
                        let e = entity.clone();
                        let p = p.clone();
                        tabbar = tabbar.child(
                            icons::icon_button(("tabbar-md", leaf_id), if on { icons::FILE_CODE } else { icons::EYE }, &tip, &th, 24.0, 16.0, on).on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = e.update(cx, |a, cx| {
                                    a.active_doc = Some(p.clone());
                                    a.toggle_markdown(cx);
                                });
                            }),
                        );
                    }
                    let e = entity.clone();
                    tabbar = tabbar.child(
                        div()
                            .id(("tabbar-menu", leaf_id))
                            .w(px(24.))
                            .h(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|this| this.bg(th.hover))
                            .child(icon_el(icons::ELLIPSIS, 16.0, th.dim))
                            .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                                cx.stop_propagation();
                                let _ = e.update(cx, |a, cx| {
                                    let items = a.group_menu_items(leaf_id);
                                    a.open_menu(ev.position, items, None, cx);
                                });
                            }),
                    );
                }
                None => {}
            }
        }

        // ── body ──
        let body_bg = if is_term_group { th.side } else { th.bg };
        let content = match &active_tab {
            Some(tab) => self.pane_content(tab, window, cx),
            None => div().into_any_element(),
        };
        let mut body = div()
            .relative()
            .flex()
            .flex_col()
            .flex_grow(1.)
            .min_h_0()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(th.panel_border)
            .bg(body_bg)
            .overflow_hidden();
        body = body.child(div().absolute().inset_0().child(self.bounds_recorder(&entity, leaf_id, true)));
        body = body.child(content);
        if self.dragging_tab.is_some() {
            let zones: [(Edge, Div); 0] = [];
            let _ = zones;
            for (edge, style_fn) in [
                (Edge::Left, 0usize),
                (Edge::Right, 1),
                (Edge::Top, 2),
                (Edge::Bottom, 3),
            ] {
                let hot = self.hover_edge == Some((leaf_id, edge));
                let mut zone = div().absolute().bg(if hot { mul_alpha(th.accent, 0.35) } else { mul_alpha(th.accent, 0.08) });
                zone = match style_fn {
                    0 => zone.left(px(0.)).top(px(0.)).bottom(px(0.)).w(px(26.)),
                    1 => zone.right(px(0.)).top(px(0.)).bottom(px(0.)).w(px(26.)),
                    2 => zone.top(px(0.)).left(px(0.)).right(px(0.)).h(px(26.)),
                    _ => zone.bottom(px(0.)).left(px(0.)).right(px(0.)).h(px(26.)),
                };
                body = body.child(zone);
            }
        }
        // drop target for tab drags
        {
            let e = entity.clone();
            body = body.on_drop(move |drag: &TabDrag, _window, cx| {
                let tab = drag.0.clone();
                let _ = e.update(cx, |a, cx| a.drop_tab_on_leaf(tab, leaf_id, cx));
            });
        }

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_grow(1.)
            .flex_shrink(1.)
            .min_w_0()
            .min_h_0()
            .child(tabbar)
            .child(body)
            .into_any_element()
    }

    fn pane_content(&mut self, tab: &Tab, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = self.theme.clone();
        match tab {
            Tab::Editor(p) if self.md.get(p).is_some_and(|m| m.on) => self.markdown_element(p, cx),
            Tab::Editor(p) => {
                let entity = self.ensure_editor(p, cx);
                let markers = self.review.markers_for_path(p);
                let owned = EditorCtx {
                    syntax: self.syntax.clone(),
                    theme: th.clone(),
                    font_size: self.settings.font_size,
                    markers: markers.clone(),
                    minimap: self.settings.minimap,
                };
                editor_element(entity, owned, window, cx)
            }
            Tab::Terminal(n) => match self.ensure_term(*n, cx) {
                Some(entity) => terminal_element(entity, TermCtx { theme: th, font_size: self.settings.font_size, copy_on_select: self.settings.copy_on_select }, window, cx),
                None => div()
                    .p(px(12.))
                    .text_size(px(13.))
                    .text_color(th.red)
                    .child(self.term_errors.get(n).cloned().unwrap_or_default())
                    .into_any_element(),
            },
            Tab::Review => self.review_pane(window, cx),
            Tab::SearchResults => self.search.element(&th, &self.syntax.clone(), &cx.entity(), cx),
            Tab::Welcome => self.welcome_element(window, cx),
        }
    }

    fn review_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = self.theme.clone();
        let entity = cx.entity();
        let Some(repo) = self.review.repo.clone() else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(th.dim)
                .child(self.review.error.clone().unwrap_or_else(|| "Loading…".into()))
                .into_any_element();
        };
        let Some(cur) = self.review.current.filter(|&c| c < repo.entries.len()) else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(th.dim)
                .child("Pick a file in Changes to review it")
                .into_any_element();
        };
        let entry = repo.entries[cur].clone();
        let fd = self.review.current_fd();
        let seen = self.review.is_viewed(cur);

        // toolbar
        let mut toolbar = div().h(px(28.)).flex_none().w_full().flex().items_center().px(px(12.)).gap(px(4.)).border_b_1().border_color(th.border).bg(th.bg);
        {
            let (dir, name) = entry.path.rsplit_once('/').unwrap_or(("", &entry.path));
            for seg in dir.split('/').filter(|s| !s.is_empty()) {
                toolbar = toolbar
                    .child(div().text_size(px(12.5)).text_color(th.faint).flex_none().child(seg.to_string()))
                    .child(icon_el(icons::CHEVRON_RIGHT, 12.0, th.faint));
            }
            let (g, gc) = icons::file_icon(name);
            toolbar = toolbar
                .child(icon_el(g, 15.0, gc))
                .child(div().text_size(px(12.5)).text_color(th.text_ui).flex_none().child(name.to_string()))
                .child(div().ml(px(6.)).text_size(px(12.)).text_color(th.git_added).flex_none().child(format!("+{}", entry.added)))
                .child(div().text_size(px(12.)).text_color(th.git_deleted).flex_none().child(format!("−{}", entry.deleted)));
            if let Some(old) = &entry.old_path {
                toolbar = toolbar.child(div().ml(px(6.)).text_size(px(12.)).text_color(th.faint).flex_none().child(format!("renamed from {old}")));
            }
        }
        toolbar = toolbar.child(div().flex_1());
        if let Some(fd) = &fd
            && !fd.hunks.is_empty()
        {
            let k = self.review.active.map(|a| a + 1).unwrap_or(0);
            let fi = self.review.order_position(cur).unwrap_or(cur) + 1;
            toolbar = toolbar.child(
                div()
                    .text_size(px(12.))
                    .text_color(th.faint)
                    .flex_none()
                    .mr(px(6.))
                    .child(format!("{k} of {} changes · file {fi} of {}", fd.hunks.len(), repo.entries.len())),
            );
        }
        {
            let mk_btn = |id: &'static str, icon: char, tip: String, on: bool, act: DiffAct, entity: Entity<AppView>, th: Theme| {
                icons::icon_button(id, icon, &tip, &th, 22.0, 16.0, on).on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |a, cx| a.diff_toolbar(act, cx));
                })
            };
            toolbar = toolbar
                .child(mk_btn("diff-prev-change", icons::ARROW_UP, "Previous Change (p)".into(), false, DiffAct::PrevChange, entity.clone(), th.clone()))
                .child(mk_btn("diff-next-change", icons::ARROW_DOWN, "Next Change (n)".into(), false, DiffAct::NextChange, entity.clone(), th.clone()))
                .child(mk_btn("diff-prev-file", icons::ARROW_LEFT, "Previous File ([)".into(), false, DiffAct::PrevFile, entity.clone(), th.clone()))
                .child(mk_btn("diff-next-file", icons::ARROW_RIGHT, "Next File (])".into(), false, DiffAct::NextFile, entity.clone(), th.clone()))
                .child(mk_btn(
                    "diff-viewed",
                    icons::CHECK,
                    if seen { "Mark as Not Viewed (v)".into() } else { "Mark as Viewed (v)".into() },
                    seen,
                    DiffAct::ToggleViewed,
                    entity.clone(),
                    th.clone(),
                ))
                .child(mk_btn(
                    "diff-edit",
                    if self.review.editing { icons::DIFF } else { icons::FILE_CODE },
                    if self.review.editing { "Show Diff".into() } else { "Edit Here (i)".into() },
                    self.review.editing,
                    DiffAct::ToggleEdit,
                    entity.clone(),
                    th.clone(),
                ))
                .child(mk_btn("diff-open", icons::GO_TO_FILE, "Open File (e)".into(), false, DiffAct::OpenInEditor, entity.clone(), th.clone()));
        }

        // Edit the working file inside the review pane (double-click a line, `i`, or
        // the toolbar button). The diff itself is one click away again.
        if self.review.editing {
            let path = repo.top.join(&entry.path);
            self.active_doc = Some(path.clone());
            let entity = self.ensure_editor(&path, cx);
            let markers = self.review.markers_for_path(&path);
            let owned = EditorCtx {
                syntax: self.syntax.clone(),
                theme: th.clone(),
                font_size: self.settings.font_size,
                markers,
                minimap: self.settings.minimap,
            };
            return div()
                .relative()
                .flex()
                .flex_col()
                .flex_grow(1.)
                .flex_shrink(1.)
                .min_h_0()
                .child(toolbar)
                .child(editor_element(entity, owned, window, cx))
                .into_any_element();
        }

        let active_range = fd.as_ref().and_then(|fd| self.review.active.and_then(|a| Some((fd.hunks.get(a).copied()?, fd.hunk_ends.get(a).copied()?))));
        let snap = crate::review::DiffSnapshot {
            fd,
            th: th.clone(),
            font_size: self.settings.font_size,
            scroll_x: self.review.scroll_x,
            active: active_range,
            fg: self.syntax.foreground(),
            minimap: self.settings.minimap,
        };

        let e_focus = entity.clone();
        let e_keys = entity.clone();
        let e_wheel = entity.clone();
        let e_dbl = entity.clone();
        let e_menu = entity.clone();
        let e_drag = entity.clone();
        let e_up = entity.clone();
        let mut wrap = div()
            .relative()
            .flex_grow(1.)
            .flex_shrink(1.)
            .min_h_0()
            .flex()
            .flex_col()
            .key_context("SlateReview")
            .track_focus(&self.review_focus)
            .child(toolbar)
            .child(div().flex_1().min_h_0().child(crate::review::diff_element(snap, entity.clone())));
        wrap = wrap
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                let _ = e_focus.update(cx, |a, cx| {
                    a.review_focus.focus(window, cx);
                    if a.review.on_minimap(ev.position) {
                        a.review.dragging_minimap = true;
                        let n = a.review.current_fd().map(|fd| fd.lines.len()).unwrap_or(0);
                        a.review.minimap_scroll_to(ev.position, n);
                    } else if ev.click_count >= 2 {
                        a.review_edit_at(ev.position, cx);
                    }
                    cx.notify();
                });
                let _ = e_dbl;
            })
            .on_mouse_down(MouseButton::Right, move |ev, _window, cx| {
                let _ = e_menu.update(cx, |a, cx| a.review_hunk_menu_at(ev.position, cx));
            })
            .on_mouse_move(move |ev, _window, cx| {
                let _ = e_drag.update(cx, |a, cx| {
                    if a.review.dragging_minimap {
                        if ev.pressed_button != Some(MouseButton::Left) {
                            a.review.dragging_minimap = false;
                            return;
                        }
                        let n = a.review.current_fd().map(|fd| fd.lines.len()).unwrap_or(0);
                        a.review.minimap_scroll_to(ev.position, n);
                        cx.notify();
                    }
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _window, cx| {
                let _ = e_up.update(cx, |a, _| a.review.dragging_minimap = false);
            })
            .on_scroll(move |ev, _window, cx| {
                let _ = e_wheel.update(cx, |a, cx| {
                    let d = ev.delta.pixel_delta(px(a.review.last_line_h.max(1.0)));
                    a.review.scroll_y -= f32::from(d.y);
                    a.review.scroll_x -= f32::from(d.x);
                    cx.notify();
                });
            })
            .on_key_down(move |ev, window, cx| {
                let handled = e_keys.update(cx, |a, cx| a.review_key(ev, window, cx));
                if handled {
                    cx.stop_propagation();
                }
            });
        let _ = e_wheel;
        wrap.into_any_element()
    }

    /// Enter review edit mode at the line under the pointer.
    fn review_edit_at(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(bounds) = self.review.last_bounds else { return };
        let Some(fd) = self.review.current_fd() else { return };
        let line_h = self.review.last_line_h.max(1.0);
        let char_w = self.review.last_char_w.max(1.0);
        let row = self.review.last_first + ((f32::from(pos.y - bounds.top())) / line_h).floor().max(0.0) as usize;
        let code_x = f32::from(bounds.left()) + self.review.last_gutter_w + 6.0 - self.review.scroll_x;
        let col = (((f32::from(pos.x) - code_x) / char_w).round() as usize).max(0);
        // Deletion-only lines have no working-file line; use the nearest one.
        let line = if fd.lines.is_empty() {
            0
        } else {
            let idx = row.min(fd.lines.len() - 1);
            fd.lines[..=idx]
                .iter()
                .rev()
                .find(|l| l.new > 0)
                .or_else(|| fd.lines[idx..].iter().find(|l| l.new > 0))
                .map(|l| l.new as usize - 1)
                .unwrap_or(0)
        };
        self.review_edit_here(line, col, cx);
    }

    fn review_edit_here(&mut self, line: usize, col: usize, cx: &mut Context<Self>) {
        let Some(repo) = self.review.repo.as_ref() else { return };
        let Some(cur) = self.review.current.filter(|&c| c < repo.entries.len()) else { return };
        let path = repo.top.join(&repo.entries[cur].path);
        let entity = self.ensure_editor(&path, cx);
        entity.update(cx, |v, _| v.doc.goto(line, col));
        self.review.editing = true;
        self.active_doc = Some(path.clone());
        self.focus_editor = Some(path);
        cx.notify();
    }

    fn diff_toolbar(&mut self, act: DiffAct, cx: &mut Context<Self>) {
        match act {
            DiffAct::PrevChange => self.review_change_step(-1, cx),
            DiffAct::NextChange => self.review_change_step(1, cx),
            DiffAct::PrevFile => {
                if let Some(ReviewAction::OpenDiff(i)) = self.review.step_file(-1) {
                    self.apply_review_action(ReviewAction::OpenDiff(i), cx);
                }
            }
            DiffAct::NextFile => {
                if let Some(ReviewAction::OpenDiff(i)) = self.review.step_file(1) {
                    self.apply_review_action(ReviewAction::OpenDiff(i), cx);
                }
            }
            DiffAct::ToggleViewed => {
                if let Some(cur) = self.review.current {
                    let was = self.review.is_viewed(cur);
                    self.review.toggle_viewed(cur);
                    if !was
                        && let Some(n) = self.review.next_unviewed(cur)
                    {
                        self.apply_review_action(ReviewAction::OpenDiff(n), cx);
                        return;
                    }
                }
            }
            DiffAct::ToggleEdit => {
                if self.review.editing {
                    self.review.editing = false;
                    self.focus_review(cx);
                } else {
                    let fd = self.review.current_fd();
                    let line = self.review.top_new_line(&fd);
                    self.review_edit_here(line, 0, cx);
                    return;
                }
            }
            DiffAct::OpenInEditor => {
                let fd = self.review.current_fd();
                let line = self.review.top_new_line(&fd);
                if let Some(ReviewAction::OpenInEditor { rel, line }) = Some(ReviewAction::OpenInEditor {
                    rel: self
                        .review
                        .repo
                        .as_ref()
                        .and_then(|r| self.review.current.and_then(|c| r.entries.get(c).map(|e| e.path.clone())))
                        .unwrap_or_default(),
                    line,
                }) {
                    self.apply_review_action(ReviewAction::OpenInEditor { rel, line }, cx);
                }
            }
        }
        cx.notify();
    }

    fn review_change_step(&mut self, d: isize, cx: &mut Context<Self>) {
        let Some(fd) = self.review.current_fd() else { return };
        if fd.hunks.is_empty() {
            return;
        }
        let vis = self.review.visible_hunk(&fd);
        let k = if d < 0 && vis < 0 { -1 } else { vis + d };
        if k < 0 || k >= fd.hunks.len() as isize {
            if let Some(ReviewAction::OpenDiff(j)) = self.review.step_file(d) {
                self.review.open(j, d < 0);
                self.show_review(cx);
            }
        } else {
            let k = k as usize;
            self.review.active = Some(k);
            let line_h = self.review.last_line_h.max(1.0);
            let top = self.review.scroll_y / line_h;
            let (s, en) = (fd.hunks[k] as f32, fd.hunk_ends[k] as f32);
            let view_rows = self.review.last_bounds.map(|b| f32::from(b.bottom() - b.top()) / line_h).unwrap_or(20.0);
            if s < top || en >= top + view_rows - 1.0 {
                self.review.scroll_to_hunk(&fd, k, line_h);
            }
        }
        cx.notify();
    }

    fn review_key(&mut self, ev: &gpui::KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = &ev.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return false;
        }
        let line_h = self.review.last_line_h.max(1.0);
        let view_h = self.review.last_bounds.map(|b| f32::from(b.bottom() - b.top())).unwrap_or(400.0);
        match ev.keystroke.key.as_str() {
            "n" if !m.shift => {
                self.review_change_step(1, cx);
                true
            }
            "p" if !m.shift => {
                self.review_change_step(-1, cx);
                true
            }
            "]" => {
                self.diff_toolbar(DiffAct::NextFile, cx);
                true
            }
            "[" => {
                self.diff_toolbar(DiffAct::PrevFile, cx);
                true
            }
            "v" if !m.shift => {
                self.diff_toolbar(DiffAct::ToggleViewed, cx);
                true
            }
            "e" if !m.shift => {
                self.diff_toolbar(DiffAct::OpenInEditor, cx);
                true
            }
            "i" if !m.shift => {
                self.diff_toolbar(DiffAct::ToggleEdit, cx);
                true
            }
            "j" | "down" => {
                self.review.scroll_y += line_h;
                cx.notify();
                true
            }
            "k" | "up" => {
                self.review.scroll_y -= line_h;
                cx.notify();
                true
            }
            "space" | "pagedown" => {
                self.review.scroll_y += view_h - 2.0 * line_h;
                cx.notify();
                true
            }
            "pageup" => {
                self.review.scroll_y -= view_h - 2.0 * line_h;
                cx.notify();
                true
            }
            "g" => {
                self.review.scroll_y = if m.shift { f32::MAX } else { 0.0 };
                cx.notify();
                true
            }
            _ => false,
        }
    }

    // ── navigator ─────────────────────────────────────────────────────────────────

    fn navigator(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = self.theme.clone();
        let entity = cx.entity();
        let left = self.settings.nav_left;
        let mut col = div()
            .relative()
            .w(px(self.nav_width))
            .flex_none()
            .flex()
            .flex_col()
            .pb(px(GAP));
        col = if left { col.pl(px(GAP)) } else { col.pr(px(GAP)) };

        // resize handle on the inner edge
        {
            let e = entity.clone();
            let mut handle = div()
                .id("nav-resize")
                .absolute()
                .top(px(0.))
                .bottom(px(0.))
                .w(px(6.))
                .cursor_col_resize()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = e.update(cx, |a, cx| {
                        a.dragging_nav = true;
                        cx.notify();
                    });
                });
            handle = if left { handle.right(px(-3.)) } else { handle.left(px(-3.)) };
            col = col.child(handle);
        }

        // The rail runs the full height of the window (the frame gradient
        // sits behind the macOS traffic lights when the navigator is
        // leftmost, with the buttons starting below them — see nav_rail);
        // only the panel card leaves room for the traffic lights, starting below the
        // title row so its header lines up with the editor tab row instead
        // of sitting a whole switcher row below it.
        let rail = self.nav_rail(&th, &entity);

        // card
        let mut card = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(th.panel_border)
            .bg(th.side)
            .overflow_hidden();
        card = card.child(self.nav_body(window, cx));
        card = card.child(self.nav_footer(window, cx, &entity));
        let mut panel = div().flex_1().min_w_0().min_h_0().flex().flex_col();
        if left && MAC {
            panel = panel.pt(px(TAB_BAR_H));
        }
        let panel = panel.child(card);
        let mut row = div().flex_1().min_h_0().min_w_0().flex().flex_row().gap(px(6.));
        row = if left { row.child(rail).child(panel) } else { row.child(panel).child(rail) };
        col.child(row).into_any_element()
    }

    /// Icon rail on the navigator's outer edge: the four views on top, then
    /// (bottom-aligned) the terminal toggle, the dock-side toggle and
    /// settings. It sits on the window frame gradient (root background).
    /// Fixed-width icons only — a row of labelled segments could not
    /// shrink below its text width and
    /// spilled over the editor tabs at narrow panel widths; the rail fits
    /// at any width. Clicking the active view's icon again hides the
    /// navigator (⌘B or the title-row pill brings it back).
    fn nav_rail(&mut self, th: &Theme, entity: &Entity<AppView>) -> AnyElement {
        let n_changes = self.review.repo.as_ref().map(|r| r.entries.len()).unwrap_or(0);
        let items: [(View, char, String); 3] = [
            (View::Explorer, icons::FILES, format!("Files ({})", shortcut("View: Show Files"))),
            (View::Scm, icons::SOURCE_CONTROL, format!("Changes ({})", shortcut("View: Show Changes"))),
            (View::Outline, icons::LIST_TREE, "Outline — symbols in this file".into()),
        ];
        let left = self.settings.nav_left;
        let mut rail = div()
            .w(px(NAV_RAIL_W))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .overflow_hidden();
        if left && MAC {
            // buttons start below the traffic lights; the frame gradient
            // itself runs behind them to the top of the window
            rail = rail.pt(px(TAB_BAR_H));
        }
        for (v, icon, tip) in items {
            let on = self.view == v;
            let badge = if v == View::Scm && n_changes > 0 {
                Some(if n_changes > 99 { "99+".to_string() } else { n_changes.to_string() })
            } else {
                None
            };
            let e = entity.clone();
            let mut wrap = div()
                .relative()
                .w(px(32.))
                .h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center();
            if on {
                // accent bar on the rail's outer edge
                let mut bar = div().absolute().top(px(8.)).w(px(3.)).h(px(16.)).rounded_full().bg(th.accent);
                bar = if left { bar.left(px(-4.)) } else { bar.right(px(-4.)) };
                wrap = wrap.child(bar);
            }
            wrap = wrap.child(
                icons::icon_button(format!("nav-seg-{}", v as u8), icon, &tip, th, 32.0, 17.0, on)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| {
                            if a.view == v {
                                a.nav_visible = false;
                            } else {
                                a.view = v;
                            }
                            cx.notify();
                        });
                    }),
            );
            if let Some(b) = badge {
                wrap = wrap.child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .right(px(0.))
                        .flex_none()
                        .px(px(4.))
                        .h(px(15.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(th.badge_bg)
                        .text_size(px(10.))
                        .text_color(th.badge_fg)
                        .child(b),
                );
            }
            rail = rail.child(wrap);
        }
        // Search is not a sidebar view anymore: its results live in an editor
        // tab (Sublime-style Find Results buffer). The button opens/focuses it.
        {
            let on = self.layout.leaf_of_tab(&Tab::SearchResults).is_some();
            let e = entity.clone();
            let mut wrap = div()
                .relative()
                .w(px(32.))
                .h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center();
            if on {
                let mut bar = div().absolute().top(px(8.)).w(px(3.)).h(px(16.)).rounded_full().bg(th.accent);
                bar = if left { bar.left(px(-4.)) } else { bar.right(px(-4.)) };
                wrap = wrap.child(bar);
            }
            wrap = wrap.child(
                icons::icon_button("nav-search", icons::SEARCH, &format!("Find in Files ({})", shortcut("Search: Find in Files")), th, 32.0, 17.0, on)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| a.open_search_tab(cx));
                    }),
            );
            rail = rail.child(wrap);
        }
        rail = rail.child(div().flex_1());
        {
            let panel_on = self.panel_visible();
            let e = entity.clone();
            rail = rail.child(
                icons::icon_button("rail-term", icons::TERMINAL, &format!("Toggle Terminal Panel ({})", shortcut("View: Toggle Terminal Panel")), th, 32.0, 17.0, panel_on)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| a.toggle_panel(cx));
                    }),
            );
        }
        {
            let e = entity.clone();
            let (icon, tip) = if left {
                (icons::LAYOUT_SIDEBAR_RIGHT, "Dock Navigator Right")
            } else {
                (icons::LAYOUT_SIDEBAR_LEFT, "Dock Navigator Left")
            };
            rail = rail.child(
                icons::icon_button("rail-dock", icon, tip, th, 32.0, 17.0, false)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| a.set_nav_side(!left, cx));
                    }),
            );
        }
        {
            let e = entity.clone();
            let th_gear = th.clone();
            rail = rail.child(
                div()
                    .id("rail-gear")
                    .w(px(32.))
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|this| this.bg(th.hover))
                    .child(icon_el(icons::GEAR, 17.0, th.dim))
                    .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                        cx.stop_propagation();
                        let _ = e.update(cx, |a, cx| {
                            let items = a.settings_menu_items();
                            a.open_menu(ev.position, items, Some(360.0), cx);
                        });
                    })
                    .when(self.menu.is_none(), |d| d.tooltip(move |_, cx| tooltip_any("Settings".into(), th_gear.clone(), cx))),
            );
        }
        rail.into_any_element()
    }

    fn nav_title(&self, th: &Theme, title: &str, sub: &str, actions: &[(char, String, NavAct)], entity: &Entity<AppView>) -> AnyElement {
        let mut row = div()
            .h(px(28.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .pl(px(12.))
            .child(div().text_size(px(12.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.text).truncate().min_w_0().child(title.to_string()));
        if !sub.is_empty() {
            row = row.child(div().ml(px(8.)).text_size(px(11.5)).text_color(th.faint).truncate().min_w_0().child(sub.to_string()));
        }
        row = row.child(div().flex_1());
        for (i, (icon, tip, act)) in actions.iter().enumerate() {
            let e = entity.clone();
            let act = *act;
            row = row.child(
                icons::icon_button(("nav-title", i), *icon, tip, th, 22.0, 15.0, false).on_click(move |_, _, cx| {
                    let _ = e.update(cx, |a, cx| a.nav_title_action(act, cx));
                }),
            );
        }
        row.into_any_element()
    }

    fn nav_title_action(&mut self, act: NavAct, cx: &mut Context<Self>) {
        match act {
            NavAct::GoFile => self.open_palette("", cx),
            NavAct::RefreshFiles => {
                self.reload_files();
                cx.notify();
            }
            NavAct::CollapseTree => {
                self.tree.collapse_all();
                cx.notify();
            }
            NavAct::ToggleVars => {
                self.outline.show_vars = !self.outline.show_vars;
                cx.notify();
            }
        }
    }

    fn nav_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = self.theme.clone();
        let entity = cx.entity();
        match self.view {
            View::Explorer => {
                let sub = if self.no_folder {
                    String::new()
                } else if self.index_ready {
                    format!("{} symbols", self.index.len())
                } else {
                    "indexing…".into()
                };
                let actions: Vec<(char, String, NavAct)> = if self.no_folder {
                    vec![]
                } else {
                    vec![
                        (icons::GO_TO_FILE, "Go to File…".into(), NavAct::GoFile),
                        (icons::REFRESH, "Refresh".into(), NavAct::RefreshFiles),
                        (icons::COLLAPSE_ALL, "Collapse Folders".into(), NavAct::CollapseTree),
                    ]
                };
                let mut col = div().flex_1().min_h_0().flex().flex_col().child(self.nav_title(&th, &self.root_name().clone(), &sub, &actions, &entity));
                if self.no_folder {
                    col = col
                        .child(div().px(px(14.)).pt(px(6.)).text_size(px(13.)).text_color(th.text_ui).child("No folder is open."))
                        .child(div().h(px(10.)).flex_none());
                    let e = entity.clone();
                    col = col.child(
                        div()
                            .id("welcome-open-folder")
                            .mx(px(14.))
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(th.accent)
                            .text_size(px(13.))
                            .text_color(th.badge_fg)
                            .cursor_pointer()
                            .hover(|this| this.bg(mul_alpha(th.accent, 0.85)))
                            .child("Open Folder…")
                            .on_click(move |_, _, cx| {
                                let _ = e.update(cx, |a, cx| a.prompt_open_folder(cx));
                            }),
                    );
                    let e = entity.clone();
                    col = col
                        .child(div().h(px(8.)).flex_none())
                        .child(
                            div()
                                .id("welcome-open-file")
                                .mx(px(14.))
                                .h(px(30.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .bg(th.side)
                                .border_1()
                                .border_color(th.border)
                                .text_size(px(13.))
                                .text_color(th.text_ui)
                                .cursor_pointer()
                                .hover(|this| this.bg(th.hover))
                                .child("Open File…")
                                .on_click(move |_, _, cx| {
                                    let _ = e.update(cx, |a, cx| a.prompt_open_file(cx));
                                }),
                        );
                } else {
                    let status = self.review.statuses();
                    let active = self.active_doc.clone();
                    col = col.child(self.tree.element(&th, active.as_deref(), &status, self.menu.is_some(), &entity));
                }
                let _ = window;
                col.into_any_element()
            }
            View::Outline => {
                let name = self.active_doc.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Outline".into());
                let vars = if self.outline.show_vars { "Hide Variables" } else { "Show Variables" };
                let here = {
                    let syms = self.cached_syms.clone();
                    panels::enclosing(&syms, self.cached_sym_line).last().map(|s| format!("in {}", s.name)).unwrap_or_default()
                };
                let mut col = div().flex_1().min_h_0().flex().flex_col();
                col = col.child(self.nav_title(&th, &name, &here, &[(icons::SYMBOL_VARIABLE, vars.to_string(), NavAct::ToggleVars)], &entity));
                let syms = (*self.cached_syms).clone();
                let path = self.active_doc.clone();
                let cur = self.active_doc.as_ref().map(|_| self.cached_sym_line);
                col = col.child(self.outline.element(&th, &syms, cur, path, &entity));
                col.into_any_element()
            }
            View::Scm => self.review.list_element(&th, &entity, cx),
        }
    }

    fn nav_footer(&mut self, _window: &Window, cx: &mut Context<Self>, entity: &Entity<AppView>) -> AnyElement {
        let th = self.theme.clone();
        let mut foot = div()
            .h(px(FOOTER_H))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .border_t_1()
            .border_color(th.border);

        // Slim status row: branch + change count on the left (they truncate
        // rather than push the cursor position out), cursor position on the
        // right. Terminal/dock/settings live on the rail now.
        let mut left = div().flex().items_center().gap(px(2.)).min_w_0().flex_1();
        if let Some(r) = self.review.repo.clone() {
            let e = entity.clone();
            let th_tip = th.clone();
            let branch_tip = format!("{} — changes since merge-base with {}", r.branch, r.base);
            left = left.child(
                div()
                    .id("foot-branch")
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.))
                    .h(px(22.))
                    .px(px(4.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|this| this.bg(th.hover))
                    .child(icon_el(icons::GIT_BRANCH, 14.0, th.dim))
                    .child(div().text_size(px(12.)).text_color(th.dim).truncate().min_w_0().child(SharedString::from(r.branch.clone())))
                    .tooltip(move |_, cx| tooltip_any(branch_tip.clone(), th_tip.clone(), cx))
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| {
                            a.show_view(View::Scm);
                            cx.notify();
                        });
                    }),
            );
            let n = r.entries.len();
            if n > 0 {
                let e = entity.clone();
                let th_tip2 = th.clone();
                let changes_tip = format!("{n} changed files vs {}", r.base);
                left = left.child(
                    div()
                        .id("foot-changes")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .h(px(22.))
                        .px(px(4.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(|this| this.bg(th.hover))
                        .child(icon_el(icons::DIFF, 14.0, th.git_modified))
                        .child(div().text_size(px(12.)).text_color(th.git_modified).child(n.to_string()))
                        .tooltip(move |_, cx| tooltip_any(changes_tip.clone(), th_tip2.clone(), cx))
                        .on_click(move |_, _, cx| {
                            let _ = e.update(cx, |a, cx| {
                                a.show_view(View::Scm);
                                cx.notify();
                            });
                        }),
                );
            }
        } else {
            left = left.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(22.))
                    .px(px(4.))
                    .child(icon_el(icons::ROOT_FOLDER, 14.0, th.dim))
                    .child(div().text_size(px(12.)).text_color(th.dim).truncate().min_w_0().child(self.root_name())),
            );
        }
        foot = foot.child(left);

        if let Some(p) = self.active_doc.clone()
            && let Some(ed_ent) = self.docs.get(&p).cloned()
        {
            let d = &ed_ent.read(cx).doc;
            let (l, c) = d.line_col();
            let mut pos = format!("{}:{}", l + 1, c + 1);
            if let Some((a, b)) = d.selection() {
                pos.push_str(&format!(" ({})", b - a));
            }
            let lang = self.syntax.find(&d.path, "").map(|s| s.name.clone()).unwrap_or_else(|| "Plain Text".into());
            let unit = d.indent_unit();
            let ind = if unit == "\t" { "Tabs".to_string() } else { format!("Spaces: {}", unit.len()) };
            let tip = format!("Ln {}, Col {} — Go to Line\n{lang} · {} · UTF-8 · {ind}", l + 1, c + 1, if d.crlf { "CRLF" } else { "LF" });
            let e = entity.clone();
            let th_tip3 = th.clone();
            let _ = &ed_ent;
            foot = foot.child(
                div()
                    .id("foot-pos")
                    .flex_none()
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|this| this.bg(th.hover))
                    .text_size(px(12.))
                    .text_color(th.dim)
                    .child(pos)
                    .tooltip(move |_, cx| tooltip_any(tip.clone(), th_tip3.clone(), cx))
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| a.open_goto_line(cx));
                    }),
            );
        }
        foot.into_any_element()
    }

    // ── welcome ───────────────────────────────────────────────────────────────────

    fn welcome_element(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = self.theme.clone();
        let entity = cx.entity();
        let no_folder = self.no_folder;
        let mut col = div().flex().flex_col().w_full().max_w(px(560.));
        // Brand eyebrow: a small accent tile + wordmark, kept quiet so the
        // heading below carries the page.
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .w(px(26.))
                        .h(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.))
                        .bg(th.accent)
                        .child(icon_el(icons::SPARKLE, 14.0, th.badge_fg)),
                )
                .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.text).child("slate")),
        );
        col = col.child(div().h(px(28.)).flex_none());
        let (heading, sub) = if no_folder {
            (
                "Start by opening a project".to_string(),
                "Open a folder to load its workspace, or open a single file — its folder (or git repository) becomes the workspace.".to_string(),
            )
        } else {
            (self.root_name(), "Jump to any symbol, review every change — or pick up where you left off.".to_string())
        };
        col = col.child(div().text_size(px(25.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.text).child(heading));
        col = col.child(div().mt(px(8.)).text_size(px(13.5)).text_color(th.dim).child(sub));
        col = col.child(div().h(px(24.)).flex_none());
        // Primary actions. An empty (no-folder) window offers two cards —
        // Open Folder as the filled primary action, Open File as secondary.
        // A workspace welcome offers the ⌘P palette field instead.
        // (id, icon, label, sublabel, keys, kind) — kind: 1 open folder, 2 open file.
        if no_folder {
            let cards: [(&'static str, char, &str, &str, &str, u8); 2] = [
                ("welcome-field", icons::FOLDER, "Open Folder…", "Open a whole workspace", shortcut("File: Open Folder…"), 1),
                ("welcome-open-file", icons::FILE, "Open File…", "Its folder becomes the workspace", "", 2),
            ];
            let mut row = div().flex().gap(px(12.)).w_full();
            for (id, icon, label, sublabel, keys, kind) in cards {
                let primary = kind == 1;
                let e = entity.clone();
                let hover = if primary { mul_alpha(th.accent, 0.9) } else { th.line_hl };
                let mut card = div()
                    .id(id)
                    .flex_1()
                    .h(px(76.))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .gap(px(12.))
                    .rounded(px(12.))
                    .bg(if primary { th.accent } else { th.input })
                    .border_1()
                    .border_color(if primary { th.accent } else { th.border_strong })
                    .cursor_pointer()
                    .hover(move |this| this.bg(hover))
                    .child(
                        div()
                            .w(px(38.))
                            .h(px(38.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(9.))
                            .bg(if primary { mul_alpha(th.badge_fg, 0.18) } else { mul_alpha(th.accent, 0.14) })
                            .child(icon_el(icon, 18.0, if primary { th.badge_fg } else { th.accent })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .min_w_0()
                            .child(div().text_size(px(14.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(if primary { th.badge_fg } else { th.text }).child(label))
                            .child(div().text_size(px(12.)).text_color(if primary { mul_alpha(th.badge_fg, 0.75) } else { th.dim }).child(sublabel)),
                    )
                    .child(div().flex_1());
                if !keys.is_empty() {
                    card = card.child(
                        div()
                            .px(px(6.))
                            .h(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(if primary { mul_alpha(th.badge_fg, 0.35) } else { th.border })
                            .text_size(px(11.5))
                            .text_color(if primary { th.badge_fg } else { th.dim })
                            .child(keys),
                    );
                }
                row = row.child(card.on_click(move |_, _, cx| {
                    let _ = e.update(cx, |a, cx| match kind {
                        1 => a.prompt_open_folder(cx),
                        _ => a.prompt_open_file(cx),
                    });
                }));
            }
            col = col.child(row);
        } else {
            let e = entity.clone();
            col = col.child(
                div()
                    .id("welcome-field")
                    .h(px(52.))
                    .w_full()
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .gap(px(10.))
                    .rounded(px(12.))
                    .bg(th.input)
                    .border_1()
                    .border_color(th.border_strong)
                    .cursor_pointer()
                    .hover(|this| this.bg(th.line_hl))
                    .child(icon_el(icons::SEARCH, 17.0, th.accent))
                    .child(div().text_size(px(14.5)).text_color(th.dim).child("Go to a file, symbol or command…"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .px(px(6.))
                            .h(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .rounded(px(5.))
                            .bg(th.bg)
                            .border_1()
                            .border_color(th.border)
                            .text_size(px(11.5))
                            .text_color(th.dim)
                            .child(shortcut("Go to File")),
                    )
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| a.open_palette("", cx));
                    }),
            );
        }
        col = col.child(div().h(px(14.)).flex_none());
        let chips = if no_folder { WELCOME_CHIPS_NO_FOLDER } else { WELCOME_CHIPS };
        let mut chip_row = div().flex().flex_wrap().gap(px(8.));
        for (i, &(label, cmd)) in chips.iter().enumerate() {
            let keys = shortcut(cmd);
            let e = entity.clone();
            let cmd = cmd.to_string();
            chip_row = chip_row.child(
                div()
                    .id(("welcome-chip", i))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(th.side)
                    .border_1()
                    .border_color(th.panel_border)
                    .cursor_pointer()
                    .hover(|this| this.bg(th.line_hl))
                    .child(
                        div()
                            .px(px(5.))
                            .h(px(18.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .rounded(px(4.))
                            .bg(th.bg)
                            .border_1()
                            .border_color(th.border)
                            .text_size(px(11.))
                            .text_color(th.dim)
                            .child(keys),
                    )
                    .child(div().text_size(px(12.5)).text_color(th.text_ui).child(label.to_string()))
                    .on_click(move |_, _, cx| {
                        let _ = e.update(cx, |a, cx| {
                            if cmd == "Commands" {
                                a.palette.show_with(">", cx);
                            } else {
                                a.run_command(&cmd, cx);
                            }
                        });
                    }),
            );
        }
        col = col.child(chip_row);

        let list_row = |this: &AppView, glyph_icon: char, glyph_col: Col, glyph_size: f32, name: &str, detail: &str, act: WelcomeListAct, entity: &Entity<AppView>, th: &Theme, idx: usize| -> AnyElement {
            let _ = this;
            let e = entity.clone();
            let name = name.to_string();
            let detail = detail.to_string();
            div()
                .id(("welcome-row", idx))
                .h(px(36.))
                .w_full()
                .flex()
                .items_center()
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|this| this.bg(th.hover))
                .child(icon_el(glyph_icon, glyph_size, glyph_col))
                .child(div().text_size(px(13.5)).text_color(th.text).flex_none().child(name))
                .child(div().ml_auto().text_size(px(12.)).text_color(th.faint).truncate().child(detail))
                .on_click(move |_, _, cx| {
                    let _ = e.update(cx, |a, cx| match act.clone() {
                        WelcomeListAct::Open(rel) => {
                            let p = a.root.join(rel);
                            a.open(&p, None, 0, true, cx);
                        }
                        WelcomeListAct::Folder(dir) => a.open_folder_path(&dir, cx),
                    });
                })
                .into_any_element()
        };

        // (label, hairline) section header used by the recent lists below.
        let section_head = |label: &'static str, th: &Theme| {
            div()
                .mt(px(30.))
                .mb(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().text_size(px(11.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.faint).child(label))
                .child(div().flex_1().h(px(1.)).bg(th.border))
                .into_any_element()
        };
        if !no_folder && !self.recent.is_empty() {
            col = col.child(section_head("RECENT FILES", &th));
            for (i, r) in self.recent.iter().take(7).enumerate() {
                let (dir, name) = r.rsplit_once('/').unwrap_or(("", r));
                let (g, gc) = icons::file_icon(name);
                col = col.child(list_row(self, g, gc, 15.0, name, dir, WelcomeListAct::Open(r.clone()), &entity, &th, i));
            }
        }
        let folders: Vec<PathBuf> = crate::platform::recent_workspaces().into_iter().filter(|p| *p != self.root).take(6).collect();
        if !folders.is_empty() {
            col = col.child(section_head(if no_folder { "RECENT FOLDERS" } else { "OTHER FOLDERS" }, &th));
            for (i, f) in folders.iter().enumerate() {
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| f.display().to_string());
                let parent = f.parent().map(tilde).unwrap_or_default();
                col = col.child(list_row(self, icons::FOLDER, th.dim, 15.0, &name, &parent, WelcomeListAct::Folder(f.clone()), &entity, &th, 100 + i));
            }
        }
        // Balanced top breathing room that shrinks on short panes instead of
        // clipping the recent lists.
        let top_pad = ((f32::from(window.bounds().size.height) - 160.0) * 0.24).clamp(32.0, 128.0);
        div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.))
            .pt(px(top_pad))
            .overflow_hidden()
            .child(col)
            .into_any_element()
    }

    // ── overlays ──────────────────────────────────────────────────────────────────

    fn toast_element(&self) -> Option<AnyElement> {
        let (msg, t) = self.status.as_ref()?;
        let age = t.elapsed().as_secs_f32();
        if age > 4.0 {
            return None;
        }
        let a = if age > 3.5 { (4.0 - age) / 0.5 } else { 1.0 };
        let th = &self.theme;
        Some(
            div()
                .absolute()
                .left(px(0.))
                .right(px(0.))
                .bottom(px(24.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(14.))
                        .py(px(7.))
                        .rounded(px(14.))
                        .bg(mul_alpha(th.list_sel, a))
                        .border_1()
                        .border_color(mul_alpha(th.border_strong, a))
                        .shadow_lg()
                        .text_size(px(12.5))
                        .text_color(mul_alpha(th.text, a))
                        .child(msg.clone()),
                )
                .into_any_element(),
        )
    }

    fn dialog_button(&self, id: &'static str, label: &str, primary: bool, entity: Entity<AppView>, act: DialogAct) -> AnyElement {
        let th = self.theme.clone();
        div()
            .id(id)
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(if primary { th.accent } else { th.input })
            .border_1()
            .border_color(if primary { th.accent } else { th.border })
            .text_size(px(13.))
            .text_color(if primary { th.badge_fg } else { th.text })
            .cursor_pointer()
            .hover(|this| this.bg(if primary { mul_alpha(th.accent, 0.85) } else { th.hover }))
            .child(label.to_string())
            .on_click(move |_, window, cx| {
                let quit = entity.update(cx, |a, cx| a.dialog_act(act.clone(), cx));
                if quit {
                    // Close via the dispatch's own window: a nested
                    // `handle.update` here would fail with "window not found"
                    // because the window is already checked out by the event
                    // dispatch, leaving the app running after "Quit Without Saving".
                    window.remove_window();
                }
            })
            .into_any_element()
    }

    fn dialogs_element(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = self.theme.clone();
        let entity = cx.entity();
        if let Some(p) = self.confirm_close.clone() {
            let name = self.rel(&p);
            return div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000066))
                .child(
                    div()
                        .w(px(380.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .p(px(16.))
                        .rounded(px(8.))
                        .bg(th.bg)
                        .border_1()
                        .border_color(th.border_strong)
                        .shadow_lg()
                        .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.text).child(format!("Save changes to {name}?")))
                        .child(div().text_size(px(13.)).text_color(th.dim).child("Your changes will be lost if you don't save them."))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .pt(px(6.))
                                .child(self.dialog_button("dlg-save", "Save", true, entity.clone(), DialogAct::CloseSave))
                                .child(self.dialog_button("dlg-discard", "Don't Save", false, entity.clone(), DialogAct::CloseDiscard))
                                .child(self.dialog_button("dlg-cancel", "Cancel", false, entity.clone(), DialogAct::CloseCancel)),
                        ),
                )
                .into_any_element();
        }
        if self.confirm_quit {
            let n = self.docs.values().filter(|e| e.read(cx).doc.dirty()).count();
            return div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000066))
                .child(
                    div()
                        .w(px(380.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .p(px(16.))
                        .rounded(px(8.))
                        .bg(th.bg)
                        .border_1()
                        .border_color(th.border_strong)
                        .shadow_lg()
                        .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.text).child(format!("{n} file(s) have unsaved changes.")))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .pt(px(6.))
                                .child(self.dialog_button("dlg-saveall", "Save All & Quit", true, entity.clone(), DialogAct::QuitSaveAll))
                                .child(self.dialog_button("dlg-quit", "Quit Without Saving", false, entity.clone(), DialogAct::QuitDiscard))
                                .child(self.dialog_button("dlg-quit-cancel", "Cancel", false, entity.clone(), DialogAct::QuitCancel)),
                        ),
                )
                .into_any_element();
        }
        div().into_any_element()
    }

    /// Returns `true` when the action means "quit now"; the caller then closes
    /// the window with the `&mut Window` it already holds.
    fn dialog_act(&mut self, act: DialogAct, cx: &mut Context<Self>) -> bool {
        match act {
            DialogAct::CloseSave => {
                if let Some(p) = self.confirm_close.take()
                    && self.save(&p, cx)
                {
                    let t = Tab::Editor(p);
                    self.layout.remove_tab(&t);
                    self.forget_tab(&t);
                }
            }
            DialogAct::CloseDiscard => {
                if let Some(p) = self.confirm_close.take()
                    && let Some(e) = self.docs.get(&p).cloned()
                {
                    let _ = e.update(cx, |v, cx| {
                        v.doc.saved_version = v.doc.version;
                        cx.notify();
                    });
                    let t = Tab::Editor(p);
                    self.layout.remove_tab(&t);
                    self.forget_tab(&t);
                }
            }
            DialogAct::CloseCancel => self.confirm_close = None,
            DialogAct::QuitSaveAll => {
                self.save_all(cx);
                self.confirm_quit = false;
                self.allow_quit = true;
                return true;
            }
            DialogAct::QuitDiscard => {
                self.confirm_quit = false;
                self.allow_quit = true;
                return true;
            }
            DialogAct::QuitCancel => self.confirm_quit = false,
        }
        cx.notify();
        false
    }

    fn menu_element(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(menu) = &self.menu else { return div().into_any_element() };
        let th = self.theme.clone();
        let entity = cx.entity();
        let items = menu.items.clone();
        let height = menu.height;
        let sel = menu.sel;
        let labels: Vec<&str> = items.iter().map(|(l, _)| l.as_str()).collect();
        let pos = menu_origin(menu.pos, menu_size(&labels, height), window.viewport_size());
        let e_close = entity.clone();
        let mut container = div()
            .absolute()
            .left(pos.x)
            .top(pos.y)
            .w(px(MENU_W))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .bg(th.side)
            .border_1()
            .border_color(th.border)
            .shadow_lg()
            .p(px(4.))
            .on_mouse_down_out(move |_, _, cx| {
                let _ = e_close.update(cx, |a, cx| {
                    a.menu = None;
                    cx.notify();
                });
            });
        let item_el = |label: &str, act: MenuAction, entity: Entity<AppView>, th: &Theme, off: usize| -> AnyElement {
            if label == MENU_SEP {
                return div().mx(px(6.)).my(px(4.)).h(px(1.)).bg(th.border).flex_none().into_any_element();
            }
            let e = entity.clone();
            let (text, keys) = split_shortcut(label);
            div()
                .id(("menu-item", off))
                .h(px(MENU_ITEM_H))
                .flex_none()
                .flex()
                .items_center()
                .px(px(8.))
                .rounded(px(4.))
                .text_size(px(13.))
                .text_color(th.text_ui)
                .cursor_pointer()
                .when(sel == Some(off), |d| d.bg(th.list_sel))
                .hover(|this| this.bg(th.hover))
                .child(div().flex_1().min_w_0().truncate().child(text.to_string()))
                .when_some(keys, |d, k| d.child(div().flex_none().ml(px(12.)).text_size(px(12.)).text_color(th.faint).child(k.to_string())))
                .on_click(move |_, _, cx| {
                    let _ = e.update(cx, |a, cx| a.apply_menu(act.clone(), cx));
                })
                .into_any_element()
        };
        if let Some(h) = height {
            let items2 = items.clone();
            let th2 = th.clone();
            let e2 = entity.clone();
            let list = uniform_list("menu-list", items2.len(), move |range, _w, _cx| {
                let mut out = vec![];
                for i in range {
                    let (label, act) = &items2[i];
                    if label == MENU_SEP {
                        out.push(div().id(format!("menu-sep-{i}")).mx(px(6.)).my(px(4.)).h(px(1.)).bg(th2.border).flex_none());
                        continue;
                    }
                    let e = e2.clone();
                    let act = act.clone();
                    out.push(
                        div()
                            .id(("menu-item", i))
                            .w_full()
                            .overflow_hidden()
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .px(px(8.))
                            .rounded(px(4.))
                            .text_size(px(13.))
                            .text_color(th2.text_ui)
                            .cursor_pointer()
                            .when(sel == Some(i), |d| d.bg(th2.list_sel))
                            .hover(|this| this.bg(th2.hover))
                            .child({
                                let (text, keys) = split_shortcut(label);
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .child(div().flex_1().min_w_0().truncate().child(SharedString::from(text.to_string())))
                                    .when_some(keys, |d, k| d.child(div().flex_none().ml(px(12.)).text_size(px(12.)).text_color(th2.faint).child(SharedString::from(k.to_string()))))
                            })
                            .on_click(move |_, _, cx| {
                                let _ = e.update(cx, |a, cx| a.apply_menu(act.clone(), cx));
                            }),
                    );
                }
                out
            })
            .w_full()
            .h(px(h));
            container = container.child(list);
        } else {
            for (i, (label, act)) in items.iter().enumerate() {
                container = container.child(item_el(label, act.clone(), entity.clone(), &th, i));
            }
        }
        container.into_any_element()
    }

    fn root_mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging_nav {
            let w = f32::from(window.bounds().size.width);
            self.nav_width = if self.settings.nav_left {
                (f32::from(ev.position.x) + 3.0).clamp(NAV_MIN_W, 560.0)
            } else {
                (w - f32::from(ev.position.x) + 3.0).clamp(NAV_MIN_W, 560.0)
            };
            cx.notify();
            return;
        }
        if let Some(d) = &self.dragging_split {
            let container = d.container;
            let id = d.id;
            let ratio = if f32::from(container.right() - container.left()) > 0.0 && f32::from(container.bottom() - container.top()) > 0.0 {
                // figure orientation from the node kind
                let is_row = matches!(find_node(&self.layout, id).map(|n| n.kind), Some(NodeKind::Split { dir: Dir::Row, .. }));
                if is_row {
                    ((f32::from(ev.position.x - container.left())) / f32::from(container.right() - container.left())).clamp(0.08, 0.92)
                } else {
                    ((f32::from(ev.position.y - container.top())) / f32::from(container.bottom() - container.top())).clamp(0.08, 0.92)
                }
            } else {
                0.5
            };
            fn set_ratio(node: &mut Node, id: u64, ratio: f32) {
                match &mut node.kind {
                    NodeKind::Split { ratio: r, a, b, .. } => {
                        if node.id == id {
                            *r = ratio;
                        } else {
                            set_ratio(a, id, ratio);
                            set_ratio(b, id, ratio);
                        }
                    }
                    _ => {}
                }
            }
            set_ratio(&mut self.layout, id, ratio);
            cx.notify();
            return;
        }
        if let Some(tab) = self.dragging_tab.clone() {
            let before = self.hover_edge;
            self.set_dragging_from_move(tab, ev.position);
            if before != self.hover_edge {
                cx.notify();
            }
        }
    }

    fn app_action(&mut self, act: AppAct, window: &mut Window, cx: &mut Context<Self>) {
        // Keys that belong to the PTY (F12, Ctrl-G, Cmd-F...) must not be
        // stolen by app actions while a terminal pane holds focus.
        let term_focused = self.terms.values().any(|e| e.read(cx).focus_handle.is_focused(window));
        match act {
            AppAct::GoToFile => self.open_palette("", cx),
            AppAct::GoToSymbolWs => self.open_palette("#", cx),
            AppAct::GoToSymbolFile => self.open_file_symbols(cx),
            AppAct::GoToLine => {
                if !term_focused {
                    self.open_goto_line(cx)
                }
            }
            AppAct::GoToDef => {
                if !term_focused {
                    if let Some(w) = self.active_doc.as_ref().and_then(|p| self.docs.get(p)).and_then(|e| e.read(cx).doc.word_string_at(e.read(cx).doc.cursor)) {
                        self.goto_definition(&w, cx);
                    }
                }
            }
            AppAct::FindRefs => {
                if !term_focused {
                    if let Some(w) = self.active_doc.as_ref().and_then(|p| self.docs.get(p)).and_then(|e| e.read(cx).doc.word_string_at(e.read(cx).doc.cursor)) {
                        self.find_references(&w, cx);
                    }
                }
            }
            AppAct::FindInFiles => self.focus_search(cx),
            AppAct::ShowFiles => self.show_view(View::Explorer),
            AppAct::ToggleMarkdown => self.toggle_markdown(cx),
            AppAct::ShowChanges => self.show_view(View::Scm),
            AppAct::ToggleNav => self.nav_visible = !self.nav_visible,
            AppAct::TogglePanel => self.toggle_panel(cx),
            AppAct::ZoomIn => self.set_font(self.settings.font_size + 1.0, cx),
            AppAct::ZoomOut => self.set_font(self.settings.font_size - 1.0, cx),
            AppAct::ZoomReset => self.set_font(13.5, cx),
            AppAct::Save => {
                if let Some(p) = self.active_doc.clone() {
                    self.save(&p, cx);
                }
            }
            AppAct::SaveAll => self.save_all(cx),
            AppAct::CloseTab => {
                if let Some(leaf) = self.focused_leaf
                    && let Some(t) = self.layout.find_leaf(leaf).and_then(|l| l.active_tab())
                {
                    self.close_tab_cx(&t, cx);
                } else if let Some(p) = self.active_doc.clone() {
                    self.close_tab_cx(&Tab::Editor(p), cx);
                }
            }
            AppAct::OpenFolder => self.prompt_open_folder(cx),
            AppAct::NewWindow => self.new_window(cx),
            // Cmd+T: in the terminal area this opens a new terminal tab,
            // anywhere else a new (empty, unnamed) editor tab.
            AppAct::NewEditorTab => {
                if term_focused {
                    self.new_terminal(cx);
                } else {
                    self.new_untitled(cx);
                }
            }
            AppAct::NewTerminal => self.new_terminal(cx),
            AppAct::FocusTerminal => self.focus_terminal(cx),
            AppAct::HistoryBack => self.go_history(true, cx),
            AppAct::HistoryFwd => self.go_history(false, cx),
            AppAct::Quit => self.request_quit(window, cx),
            AppAct::FindInFile => {
                if !term_focused {
                    if let Some(p) = self.active_doc.clone()
                        && let Some(e) = self.docs.get(&p).cloned()
                    {
                        crate::editor::open_find_on(&e, false, cx);
                    }
                }
            }
            AppAct::FindReplace => {
                if !term_focused {
                    if let Some(p) = self.active_doc.clone()
                        && let Some(e) = self.docs.get(&p).cloned()
                    {
                        crate::editor::open_find_on(&e, true, cx);
                    }
                }
            }
            AppAct::CmdPalette => self.palette.show_with(">", cx),
        }
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum DiffAct {
    PrevChange,
    NextChange,
    PrevFile,
    NextFile,
    ToggleViewed,
    ToggleEdit,
    OpenInEditor,
}

#[derive(Clone)]
enum DialogAct {
    CloseSave,
    CloseDiscard,
    CloseCancel,
    QuitSaveAll,
    QuitDiscard,
    QuitCancel,
}

#[derive(Clone)]
enum WelcomeListAct {
    Open(String),
    Folder(PathBuf),
}

#[derive(Clone, Copy, Debug)]
enum AppAct {
    GoToFile,
    GoToSymbolWs,
    GoToSymbolFile,
    GoToLine,
    GoToDef,
    FindRefs,
    FindInFiles,
    ShowFiles,
    ShowChanges,
    ToggleNav,
    TogglePanel,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Save,
    SaveAll,
    CloseTab,
    OpenFolder,
    NewWindow,
    NewEditorTab,
    NewTerminal,
    FocusTerminal,
    HistoryBack,
    HistoryFwd,
    Quit,
    FindInFile,
    FindReplace,
    CmdPalette,
    ToggleMarkdown,
}

/// `#rrggbb`, for colours handed to SVG (mermaid diagrams).
fn css_hex(c: gpui::Hsla) -> String {
    let c = gpui::Rgba::from(c);
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

fn tilde(p: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    match p.strip_prefix(&home) {
        Ok(r) if !home.as_os_str().is_empty() => format!("~/{}", r.display()),
        _ => p.display().to_string(),
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        log::debug!(target: "slate::frame", "app render");
        self.own_window = Some(window.window_handle());
        self.pump(cx);
        if !self.focus_lost_registered {
            // An open menu takes Escape, the arrow keys and Enter before key
            // bindings do (the editor's own Up/Down/Enter would win otherwise).
            let me = cx.entity().downgrade();
            let wid = window.window_handle().window_id();
            let sub = cx.intercept_keystrokes(move |ev, window, cx| {
                if window.window_handle().window_id() != wid || ev.keystroke.modifiers.modified() {
                    return;
                }
                let key = ev.keystroke.key.clone();
                if me.update(cx, |a, cx| a.menu_key(&key, cx)).unwrap_or(false) {
                    cx.stop_propagation();
                }
            });
            self._subs.push(sub);
            self.focus_lost_registered = true;
            let sub = cx.on_focus_lost(window, |this: &mut AppView, window, cx| {
                let fh = this.root_focus.clone();
                window.focus(&fh, cx);
            });
            self._subs.push(sub);
        }
        let had_pending_focus = self.focus_editor.is_some() || self.focus_review.is_some() || self.focus_term.is_some() || self.palette.focus_pending || self.search.focus_pending;
        // pending focus requests
        // Focus requests for just-created entities can be dropped if the
        // element isn't in the tree yet on the first frame; retry until
        // the focus sticks. The baseline is whatever was focused when the
        // request was first seen: retry while focus is still there (or
        // nowhere/root), but drop the request if the user focused
        // something else in the meantime.
        if self.focus_editor.is_some() {
            if self.focus_editor_baseline.is_none() {
                self.focus_editor_baseline = Some(window.focused(cx));
            }
            let baseline = self.focus_editor_baseline.clone().unwrap();
            match self.focus_editor.clone().and_then(|p| self.docs.get(&p).cloned()) {
                Some(e) => {
                    let fh = e.read(cx).focus_handle.clone();
                    if fh.is_focused(window) {
                        self.focus_editor = None;
                        self.focus_editor_baseline = None;
                    } else {
                        let cur = window.focused(cx);
                        let user_took_over = cur.is_some() && cur != baseline && !self.root_focus.is_focused(window);
                        if user_took_over {
                            self.focus_editor = None;
                            self.focus_editor_baseline = None;
                        } else {
                            window.focus(&fh, cx);
                        }
                    }
                }
                None => {
                    self.focus_editor = None;
                    self.focus_editor_baseline = None;
                }
            }
        }
        if let Some((baseline, tries)) = self.focus_review.clone() {
            let fh = self.review_focus.clone();
            let cur = window.focused(cx);
            let baseline = baseline.unwrap_or_else(|| cur.clone());
            let user_took_over = cur.is_some() && cur != baseline && cur.as_ref() != Some(&fh) && !self.root_focus.is_focused(window);
            if fh.is_focused(window) || user_took_over || self.focus_editor.is_some() || tries == 0 {
                self.focus_review = None;
            } else {
                window.focus(&fh, cx);
                self.focus_review = Some((Some(baseline), tries - 1));
            }
        }
        if self.focus_term.is_some() {
            if self.focus_term_baseline.is_none() {
                self.focus_term_baseline = Some(window.focused(cx));
            }
            let baseline = self.focus_term_baseline.clone().unwrap();
            match self.focus_term.and_then(|n| self.terms.get(&n).cloned()) {
                Some(e) => {
                    let fh = e.read(cx).focus_handle.clone();
                    if fh.is_focused(window) {
                        self.focus_term = None;
                        self.focus_term_baseline = None;
                    } else {
                        let cur = window.focused(cx);
                        let user_took_over = cur.is_some() && cur != baseline && !self.root_focus.is_focused(window);
                        if user_took_over {
                            self.focus_term = None;
                            self.focus_term_baseline = None;
                        } else {
                            window.focus(&fh, cx);
                        }
                    }
                }
                None => {
                    self.focus_term = None;
                    self.focus_term_baseline = None;
                }
            }
        }
        if self.palette.focus_pending {
            self.palette.focus_pending = false;
            let fh = self.palette.input.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
        }
        if self.search.focus_pending {
            self.search.focus_pending = false;
            let fh = self.search.input.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
        }
        // Remember the last editor/terminal that actually held focus.
        if let Some(cur) = window.focused(cx) {
            if let Some((p, _)) = self.docs.iter().find(|(_, e)| e.read(cx).focus_handle == cur) {
                let p = p.clone();
                if self.last_focused != Some(LastFocus::Editor(p.clone())) {
                    self.last_focused = Some(LastFocus::Editor(p));
                }
            } else if let Some((n, _)) = self.terms.iter().find(|(_, e)| e.read(cx).focus_handle == cur) {
                let n = *n;
                if self.last_focused != Some(LastFocus::Terminal(n)) {
                    self.last_focused = Some(LastFocus::Terminal(n));
                }
            }
        }
        // Focus fallback: GPUI blurs focus to *nothing* when clicking non-focusable UI
        // (tree rows, buttons, tab pills...), which leaves the key context stack empty
        // and makes global shortcuts (Cmd+P etc.) stop resolving. Whenever nothing we
        // know about is focused, restore the last interacted editor/terminal
        // (default: the active editor), falling back to the root so app-level
        // actions always dispatch.
        if !had_pending_focus && (window.focused(cx).is_none() || self.root_focus.is_focused(window)) {
            let want = match &self.last_focused {
                Some(LastFocus::Editor(p)) if self.docs.contains_key(p) => Some(Tab::Editor(p.clone())),
                Some(LastFocus::Terminal(n)) if self.terms.contains_key(n) => Some(Tab::Terminal(*n)),
                _ => self.active_doc.clone().filter(|p| self.docs.contains_key(p)).map(Tab::Editor),
            };
            let target = self.layout.focus_target(want.as_ref(), self.focused_leaf);
            self.focus_now(target, window, cx);
        }
        // active doc / focused leaf from actual focus (visible editors only)
        {
            let mut all = vec![];
            self.layout.collect_tabs(&mut all);
            let mut seen_leaf: Vec<u64> = vec![];
            for (leaf_id, tab) in &all {
                if seen_leaf.contains(leaf_id) {
                    continue;
                }
                if let Some(active) = self.layout.find_leaf(*leaf_id).and_then(|l| l.active_tab())
                    && active == *tab
                    && let Tab::Editor(p) = tab
                    && let Some(e) = self.docs.get(p)
                    && e.read(cx).focus_handle.is_focused(window)
                {
                    self.active_doc = Some(p.clone());
                    self.focused_leaf = Some(*leaf_id);
                }
                seen_leaf.push(*leaf_id);
            }
        }
        if self.focused_leaf.is_none() {
            self.focused_leaf = Some(self.layout.first_leaf());
        }
        // review base input sync (once per Review instance)
        if !self.base_synced
            && let Some(repo) = &self.review.repo
        {
            let b = repo.base.clone();
            self.review.set_base_text(&b, cx, false);
            self.base_synced = true;
        }

        let th = self.theme.clone();
        let entity = cx.entity();
        let mut top_leaves = vec![];
        self.layout.top_leaves(&mut top_leaves);
        let top_left = self.layout.first_leaf();
        let top_right = top_leaves.last().copied().unwrap_or(top_left);
        // duplicate file names (tabs also show their folder)
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (_, t) in self.all_tabs() {
            if let Tab::Editor(p) = t {
                *seen.entry(p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).or_default() += 1;
            }
        }
        let dupes: HashSet<String> = seen.into_iter().filter(|(_, n)| *n > 1).map(|(k, _)| k).collect();

        let main_el = self.node_element(self.layout.id, top_left, top_right, &dupes, window, cx);

        // The exposed window background around the cards (top title band,
        // side gutters + rail, bottom strip) is a diagonal frame gradient:
        // a randomised tint at the sidebar-side top corner (135° = →↘ when
        // docked left, 225° = →↙ mirrored when docked right) fading into
        // the plain window colour by ~10% of the diagonal — a very short,
        // subtle glassy sheen hugging the corner, not a wash across the
        // whole window. Cards/panels are opaque and cover it.
        let frame_grad = gpui::linear_gradient(
            if self.settings.nav_left { 135.0 } else { 225.0 },
            gpui::linear_color_stop(th.frame_gradient_from(self.frame_hue), 0.0),
            gpui::linear_color_stop(th.window, 0.10),
        );
        let mut root_el = div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(frame_grad)
            .key_context("Slate")
            .track_focus(&self.root_focus)

            .text_size(px(13.))
            .text_color(th.text_ui)
            .font_family(crate::icons::UI_FAMILY);

        // app actions
        macro_rules! app_on {
            ($action:ty, $act:expr) => {{
                let e = entity.clone();
                root_el = root_el.on_action(move |_: &$action, window, cx| {
                    let _ = e.update(cx, |a, cx| a.app_action($act, window, cx));
                });
            }};
        }
        app_on!(AppGoToFile, AppAct::GoToFile);
        app_on!(AppGoToSymbolWs, AppAct::GoToSymbolWs);
        app_on!(AppGoToSymbolFile, AppAct::GoToSymbolFile);
        app_on!(AppGoToLine, AppAct::GoToLine);
        app_on!(AppGoToDef, AppAct::GoToDef);
        app_on!(AppFindRefs, AppAct::FindRefs);
        app_on!(AppFindInFiles, AppAct::FindInFiles);
        app_on!(AppShowFiles, AppAct::ShowFiles);
        app_on!(AppToggleMarkdown, AppAct::ToggleMarkdown);
        app_on!(AppShowChanges, AppAct::ShowChanges);
        app_on!(AppToggleNav, AppAct::ToggleNav);
        app_on!(AppTogglePanel, AppAct::TogglePanel);
        app_on!(AppZoomIn, AppAct::ZoomIn);
        app_on!(AppZoomOut, AppAct::ZoomOut);
        app_on!(AppZoomReset, AppAct::ZoomReset);
        app_on!(AppSave, AppAct::Save);
        app_on!(AppSaveAll, AppAct::SaveAll);
        app_on!(AppCloseTab, AppAct::CloseTab);
        app_on!(AppOpenFolder, AppAct::OpenFolder);
        app_on!(AppNewWindow, AppAct::NewWindow);
        app_on!(AppNewEditorTab, AppAct::NewEditorTab);
        app_on!(AppNewTerminal, AppAct::NewTerminal);
        app_on!(AppFocusTerminal, AppAct::FocusTerminal);
        // Cmd+<number>: switch to the nth tab (editor group or terminal panel)
        macro_rules! tab_on {
            ($action:ty, $i:expr) => {{
                let e = entity.clone();
                let i = $i;
                root_el = root_el.on_action(move |_: &$action, window, cx| {
                    let _ = e.update(cx, |a, cx| a.activate_tab_by_number(i, window, cx));
                });
            }};
        }
        tab_on!(AppActivateTab1, 0);
        tab_on!(AppActivateTab2, 1);
        tab_on!(AppActivateTab3, 2);
        tab_on!(AppActivateTab4, 3);
        tab_on!(AppActivateTab5, 4);
        tab_on!(AppActivateTab6, 5);
        tab_on!(AppActivateTab7, 6);
        tab_on!(AppActivateTab8, 7);
        tab_on!(AppActivateTab9, 8);
        app_on!(AppHistoryBack, AppAct::HistoryBack);
        app_on!(AppHistoryFwd, AppAct::HistoryFwd);
        app_on!(AppQuit, AppAct::Quit);
        app_on!(AppFindInFile, AppAct::FindInFile);
        app_on!(AppFindReplace, AppAct::FindReplace);
        app_on!(AppCmdPalette, AppAct::CmdPalette);

        // mouse: back/forward buttons, drag-split/nav tracking, tab drag tracking
        {
            let e = entity.clone();
            root_el = root_el.on_mouse_down(MouseButton::Navigate(gpui::NavigationDirection::Back), move |_, _, cx| {
                let _ = e.update(cx, |a, cx| a.go_history(true, cx));
            });
            let e = entity.clone();
            root_el = root_el.on_mouse_down(MouseButton::Navigate(gpui::NavigationDirection::Forward), move |_, _, cx| {
                let _ = e.update(cx, |a, cx| a.go_history(false, cx));
            });
            // Dragging the exposed frame gradient (the gutters, bottom strip
            // and any other area not covered by a card) moves the window, just
            // like the tab bar does. Child handlers bubble up here, so we only
            // start a move when the press landed outside every leaf/split card
            // and outside the navigator column — clicks inside panes, the nav,
            // the palette, etc. are left alone.
            let e = entity.clone();
            root_el = root_el.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                let pos = ev.position;
                let (nav_visible, nav_left, nav_w) = {
                    let a = e.read(cx);
                    (a.nav_visible, a.settings.nav_left, a.nav_width)
                };
                let x = f32::from(pos.x);
                let w = f32::from(window.bounds().size.width);
                if nav_visible {
                    let nav_edge = if nav_left { nav_w } else { w - nav_w };
                    let in_nav = if nav_left { x < nav_edge } else { x > nav_edge };
                    // The icon rail sits on the frame gradient, so drags there
                    // move the window too (the buttons stop propagation
                    // themselves); only the panel card stays excluded.
                    let rail_x = if nav_left { GAP } else { nav_edge - GAP - NAV_RAIL_W };
                    let in_rail = x >= rail_x && x <= rail_x + NAV_RAIL_W;
                    // Docked left, the nav panel is pushed down below the tab
                    // bar row, so the gradient band above it (where the traffic
                    // lights sit) is frame, not card — drags there move the
                    // window as well.
                    let top_band = nav_left && MAC && pos.y < px(TAB_BAR_H);
                    if in_nav && !in_rail && !top_band {
                        return;
                    }
                }
                let over_card = {
                    let a = e.read(cx);
                    a.leaf_bounds.values().any(|b| b.contains(&pos))
                        || a.split_bounds.values().any(|b| b.contains(&pos))
                };
                if !over_card {
                    window.start_window_move();
                }
            });
            let e = entity.clone();
            root_el = root_el.on_mouse_move(move |ev, window, cx| {
                let _ = e.update(cx, |a, cx| a.root_mouse_move(ev, window, cx));
            });
            let e = entity.clone();
            root_el = root_el.on_mouse_up(MouseButton::Left, move |_, _, cx| {
                let _ = e.update(cx, |a, cx| {
                    a.dragging_nav = false;
                    a.dragging_split = None;
                    cx.notify();
                });
            });
            let e = entity.clone();
            root_el = root_el.on_drag_move::<TabDrag>(move |ev, _window, cx| {
                let tab = ev.drag(cx).0.clone();
                let pos = ev.event.position;
                let _ = e.update(cx, |a, cx| {
                    let before = (a.dragging_tab.is_some(), a.hover_edge);
                    a.set_dragging_from_move(tab, pos);
                    if before != (a.dragging_tab.is_some(), a.hover_edge) {
                        cx.notify();
                    }
                });
            });
        }

        // main area
        let mut main_div = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .pl(px(GAP))
            .pr(px(GAP))
            .pb(px(GAP));
        main_div = main_div.child(main_el);
        if self.nav_visible && self.settings.nav_left {
            root_el = root_el.child(self.navigator(window, cx));
        }
        root_el = root_el.child(main_div);
        if self.nav_visible && !self.settings.nav_left {
            root_el = root_el.child(self.navigator(window, cx));
        }

        // palette overlay
        if self.palette.open {
            let src = Sources { files: &self.files, index: &self.index, index_ready: self.index_ready, commands: commands_with_keys(), recent: &self.recent };
            let top = (f32::from(window.bounds().size.height) * 0.16).clamp(40.0, 180.0);
            let pal_el = self.palette.element(&th, &src, top, &entity, window, cx);
            root_el = root_el.child(pal_el);
        }

        // menu, dialogs, toast
        root_el = root_el.child(self.menu_element(window, cx));
        root_el = root_el.child(self.dialogs_element(cx));
        if let Some(t) = self.toast_element() {
            root_el = root_el.child(t);
        }

        // empty layout (all closed): quiet wordmark + shortcut hints + drag region
        if self.all_tabs().is_empty() {
            let hints = format!(
                "{} find a file  ·  {} commands  ·  {} new window",
                shortcut("Go to File"),
                shortcut("Commands"),
                shortcut("File: New Window")
            );
            root_el = root_el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, move |ev, window, _cx| {
                        if ev.click_count >= 2 {
                            window.zoom_window();
                        } else if ev.position.y < px(TAB_BAR_H) {
                            window.start_window_move();
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(10.))
                            .child(div().text_size(px(40.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(th.faint).child("slate"))
                            .child(div().text_size(px(12.5)).text_color(th.fainter).child(hints)),
                    ),
            );
        }

        root_el
    }
}

/// Register all key bindings (editor/input/terminal/app contexts).
pub fn bind_keys(cx: &mut GpuiApp) {
    cx.bind_keys(keymap(MAC).0);
}

/// One key binding as written: keystroke spec, action and context.
struct KeyDef {
    keys: String,
    action: Box<dyn gpui::Action>,
    ctx: Option<&'static str>,
}

/// The keymap for macOS (`mac`) or other platforms, as GPUI bindings plus the
/// specs they were made from (the source for shortcut labels).
fn keymap(mac: bool) -> (Vec<KeyBinding>, Vec<KeyDef>) {
    use crate::editor::*;
    use crate::input::*;
    let p = if mac { "cmd" } else { "ctrl" };
    let w = if mac { "alt" } else { "ctrl" };
    let mut bindings: Vec<KeyBinding> = vec![];
    let mut defs: Vec<KeyDef> = vec![];
    macro_rules! bind {
        ($key:expr, $action:expr, $ctx:expr) => {{
            let keys: String = $key;
            defs.push(KeyDef { keys: keys.clone(), action: Box::new($action), ctx: $ctx });
            bindings.push(KeyBinding::new(Box::leak(keys.into_boxed_str()), $action, $ctx))
        }};
    }
    // ── editor context ──
    // Not inside the find bar: keys typed there must not edit the document.
    let ed = Some("SlateEditor && !FindBar");
    bind!("left".to_string(), EdLeft, ed);
    bind!("right".to_string(), EdRight, ed);
    bind!("up".to_string(), EdUp, ed);
    bind!("down".to_string(), EdDown, ed);
    bind!("shift-left".to_string(), EdSelectLeft, ed);
    bind!("shift-right".to_string(), EdSelectRight, ed);
    bind!("shift-up".to_string(), EdSelectUp, ed);
    bind!("shift-down".to_string(), EdSelectDown, ed);
    bind!("pageup".to_string(), EdPageUp, ed);
    bind!("pagedown".to_string(), EdPageDown, ed);
    bind!("shift-pageup".to_string(), EdSelectPageUp, ed);
    bind!("shift-pagedown".to_string(), EdSelectPageDown, ed);
    bind!("home".to_string(), EdHome, ed);
    bind!("end".to_string(), EdEnd, ed);
    bind!("shift-home".to_string(), EdSelectHome, ed);
    bind!("shift-end".to_string(), EdSelectEnd, ed);
    bind!("backspace".to_string(), EdBackspace, ed);
    bind!("delete".to_string(), EdDelete, ed);
    bind!("enter".to_string(), EdEnter, ed);
    bind!("tab".to_string(), EdTab, ed);
    bind!("shift-tab".to_string(), EdShiftTab, ed);
    bind!("escape".to_string(), EdEscape, ed);
    bind!("f12".to_string(), EdGotoDef, ed);
    bind!("shift-f12".to_string(), EdFindRefs, ed);
    bind!("alt-up".to_string(), EdMoveLineUp, ed);
    bind!("alt-down".to_string(), EdMoveLineDown, ed);
    bind!(format!("{w}-left"), EdWordLeft, ed);
    bind!(format!("{w}-right"), EdWordRight, ed);
    bind!(format!("{w}-shift-left"), EdSelectWordLeft, ed);
    bind!(format!("{w}-shift-right"), EdSelectWordRight, ed);
    bind!(format!("{w}-backspace"), EdWordBackspace, ed);
    bind!(format!("{w}-delete"), EdWordDelete, ed);
    if mac {
        bind!(format!("{p}-up"), EdDocHome, ed);
        bind!(format!("{p}-down"), EdDocEnd, ed);
    }
    bind!(format!("{p}-home"), EdDocHome, ed);
    bind!(format!("{p}-end"), EdDocEnd, ed);
    bind!(format!("{p}-shift-home"), EdSelectDocHome, ed);
    bind!(format!("{p}-shift-end"), EdSelectDocEnd, ed);
    if mac {
        bind!(format!("{p}-shift-up"), EdSelectDocHome, ed);
        bind!(format!("{p}-shift-down"), EdSelectDocEnd, ed);
    }
    if mac {
        bind!(format!("{p}-left"), EdHome, ed);
        bind!(format!("{p}-right"), EdEnd, ed);
        bind!(format!("{p}-backspace"), EdLineBackspace, ed);
        // gpui matches keystrokes strictly, so cmd-left never fires for
        // cmd-shift-left — bind the selecting variants explicitly.
        bind!(format!("{p}-shift-left"), EdSelectHome, ed);
        bind!(format!("{p}-shift-right"), EdSelectEnd, ed);
    }
    bind!(format!("{p}-enter"), EdInsertLineBelow, ed);
    bind!(format!("{p}-shift-enter"), EdInsertLineAbove, ed);
    bind!(format!("{p}-/"), EdToggleComment, ed);
    bind!(format!("{p}-shift-k"), EdDeleteLine, ed);
    bind!(format!("{p}-shift-d"), EdDuplicateLine, ed);
    bind!(format!("{p}-]"), EdIndentLines, ed);
    bind!(format!("{p}-["), EdOutdent, ed);
    bind!(format!("{p}-l"), EdSelectLine, ed);
    bind!(format!("{p}-a"), EdSelectAll, ed);
    bind!(format!("{p}-z"), EdUndo, ed);
    bind!(format!("{p}-shift-z"), EdRedo, ed);
    bind!(format!("{p}-d"), EdNextOccurrence, ed);
    bind!(format!("{p}-c"), EdCopy, ed);
    bind!(format!("{p}-x"), EdCut, ed);
    bind!(format!("{p}-v"), EdPaste, ed);
    if !mac {
        bind!("ctrl-y".to_string(), EdRedo, ed);
    }
    // ── find bar (inside the editor) ──
    let fb = Some("FindBar");
    bind!("tab".to_string(), FindNextField, fb);
    bind!("shift-tab".to_string(), FindPrevField, fb);
    bind!("shift-enter".to_string(), FindPrevMatch, fb);
    // ── single-line input context ──
    let inp = Some("SlateInput");
    bind!("left".to_string(), InputLeft, inp);
    bind!("right".to_string(), InputRight, inp);
    bind!("shift-left".to_string(), InputSelectLeft, inp);
    bind!("shift-right".to_string(), InputSelectRight, inp);
    bind!("home".to_string(), InputHome, inp);
    bind!("end".to_string(), InputEnd, inp);
    bind!("shift-home".to_string(), InputSelectHome, inp);
    bind!("shift-end".to_string(), InputSelectEnd, inp);
    bind!("backspace".to_string(), InputBackspace, inp);
    bind!("delete".to_string(), InputDelete, inp);
    bind!("enter".to_string(), InputEnter, inp);
    bind!("escape".to_string(), InputEscape, inp);
    bind!(format!("{w}-left"), InputWordLeft, inp);
    bind!(format!("{w}-right"), InputWordRight, inp);
    bind!(format!("{w}-shift-left"), InputSelectWordLeft, inp);
    bind!(format!("{w}-shift-right"), InputSelectWordRight, inp);
    bind!(format!("{w}-backspace"), InputDeleteWordLeft, inp);
    bind!(format!("{w}-delete"), InputDeleteWordRight, inp);
    bind!(format!("{p}-backspace"), InputDeleteToStart, inp);
    if MAC {
        bind!(format!("{p}-shift-left"), InputSelectHome, inp);
        bind!(format!("{p}-shift-right"), InputSelectEnd, inp);
    }
    bind!(format!("{p}-a"), InputSelectAll, inp);
    bind!(format!("{p}-c"), InputCopy, inp);
    bind!(format!("{p}-x"), InputCut, inp);
    bind!(format!("{p}-v"), InputPaste, inp);
    bind!(format!("{p}-z"), InputUndo, inp);
    bind!(format!("{p}-shift-z"), InputRedo, inp);
    // ── terminal context ──
    // macOS: Cmd+V paste. Elsewhere Ctrl+Shift+V (plain Ctrl+V stays 0x16
    // for TUIs that use it, e.g. visual-block mode).
    if mac {
        bind!(format!("{p}-v"), crate::terminal::TermPaste, Some("SlateTerminal"));
    } else {
        bind!("ctrl-shift-v".to_string(), crate::terminal::TermPaste, Some("SlateTerminal"));
    }
    // ── app (root) context ──
    bind!(format!("{p}-p"), AppGoToFile, None);
    // Cmd+T: new editor tab (new terminal tab while the terminal is focused —
    // the app_action handler branches on focus); symbol search moved to Cmd+R
    // (file) and Cmd+⇧R (workspace).
    bind!(format!("{p}-t"), AppNewEditorTab, None);
    bind!(format!("{p}-r"), AppGoToSymbolFile, None);
    bind!(format!("{p}-shift-r"), AppGoToSymbolWs, None);
    bind!("cmd-shift-o".to_string(), AppGoToSymbolFile, None);
    bind!("ctrl-g".to_string(), AppGoToLine, None);
    bind!(format!("f12"), AppGoToDef, None);
    bind!("shift-f12".to_string(), AppFindRefs, None);
    bind!(format!("{p}-shift-f"), AppFindInFiles, None);
    bind!(format!("{p}-shift-e"), AppShowFiles, None);
    // Markdown view mode. Scoped, so the terminal keeps Ctrl+Shift+V for paste.
    bind!(format!("{p}-shift-v"), AppToggleMarkdown, Some("SlateEditor && !FindBar"));
    bind!(format!("{p}-shift-v"), AppToggleMarkdown, Some("MarkdownPreview"));
    bind!(format!("{p}-shift-g"), AppShowChanges, None);
    bind!(format!("{p}-b"), AppToggleNav, None);
    bind!(format!("{p}-j"), AppTogglePanel, None);
    bind!(format!("{p}-="), AppZoomIn, None);
    bind!(format!("{p}-shift-="), AppZoomIn, None);
    bind!(format!("{p}-minus"), AppZoomOut, None);
    bind!(format!("{p}-0"), AppZoomReset, None);
    // Cmd+<number>: switch to the corresponding tab
    bind!(format!("{p}-1"), AppActivateTab1, None);
    bind!(format!("{p}-2"), AppActivateTab2, None);
    bind!(format!("{p}-3"), AppActivateTab3, None);
    bind!(format!("{p}-4"), AppActivateTab4, None);
    bind!(format!("{p}-5"), AppActivateTab5, None);
    bind!(format!("{p}-6"), AppActivateTab6, None);
    bind!(format!("{p}-7"), AppActivateTab7, None);
    bind!(format!("{p}-8"), AppActivateTab8, None);
    bind!(format!("{p}-9"), AppActivateTab9, None);
    bind!(format!("{p}-s"), AppSave, None);
    bind!(format!("alt-{p}-s"), AppSaveAll, None);
    bind!(format!("{p}-w"), AppCloseTab, None);
    bind!(format!("{p}-o"), AppOpenFolder, None);
    bind!(format!("{p}-shift-n"), AppNewWindow, None);
    bind!("ctrl-shift-`".to_string(), AppNewTerminal, None);
    bind!("ctrl-`".to_string(), AppFocusTerminal, None);
    bind!(format!("{p}-f"), AppFindInFile, None);
    bind!(format!("alt-{p}-f"), AppFindReplace, None);
    bind!(format!("{p}-shift-p"), AppCmdPalette, None);
    bind!(format!("{p}-q"), AppQuit, None);
    if mac {
        bind!("ctrl-minus".to_string(), AppHistoryBack, None);
        bind!("ctrl-shift-minus".to_string(), AppHistoryFwd, None);
    } else {
        bind!("alt-left".to_string(), AppHistoryBack, Some("Slate"));
        bind!("alt-right".to_string(), AppHistoryFwd, Some("Slate"));
    }
    (bindings, defs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(id: u64, a: Node, b: Node) -> Node {
        Node { id, kind: NodeKind::Split { dir: Dir::Col, ratio: 0.7, a: Box::new(a), b: Box::new(b) } }
    }
    fn showing(mut n: Node, tab: &Tab) -> Node {
        if let NodeKind::Leaf { tabs, active } = &mut n.kind {
            *active = tabs.iter().position(|t| t == tab).unwrap();
        }
        n
    }

    #[test]
    fn file_tree_menus_fit_files_and_folders() {
        let labels = |v: &[(String, MenuAction)]| v.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>();
        let f = tree_menu_items(Path::new("/w/src/a.rs"), "src/a.rs", false, false);
        assert_eq!(labels(&f), ["Open", "Open to the Side", MENU_SEP, "Open Folder in Terminal", MENU_SEP, "Copy Path", "Copy Relative Path"]);
        // A file's terminal starts in its folder.
        assert!(f.iter().any(|(_, a)| matches!(a, MenuAction::TerminalAt(d) if d == Path::new("/w/src"))));
        let d = tree_menu_items(Path::new("/w/src"), "src", true, true);
        assert_eq!(labels(&d), ["Collapse", "Open in Terminal", MENU_SEP, "Copy Path", "Copy Relative Path"]);
        assert!(matches!(&d[0].1, MenuAction::ToggleFolder(r) if r == "src"));
        assert_eq!(labels(&tree_menu_items(Path::new("/w/src"), "src", true, false))[0], "Expand");
    }

    #[test]
    fn menus_open_where_they_fit() {
        use gpui::{point, size};
        let view = size(px(1000.), px(800.));
        let menu = size(px(230.), px(200.));
        // Room to the right and below: at the pointer.
        assert_eq!(menu_origin(point(px(100.), px(100.)), menu, view), point(px(100.), px(100.)));
        // Near the right edge: to the left of the pointer.
        assert_eq!(menu_origin(point(px(900.), px(100.)), menu, view), point(px(670.), px(100.)));
        // Near the bottom: above the pointer.
        assert_eq!(menu_origin(point(px(100.), px(700.)), menu, view), point(px(100.), px(500.)));
        // Taller than the room above and below: kept inside the window.
        let tall = size(px(230.), px(700.));
        assert_eq!(menu_origin(point(px(100.), px(400.)), tall, view), point(px(100.), px(4.)));
        // Item heights: two items and a separator, plus padding and border.
        assert_eq!(menu_size(&["Cut", MENU_SEP, "Copy"], None).height, px(26. + 9. + 26. + 10.));
    }

    #[test]
    fn arrow_keys_walk_menu_items_past_separators() {
        let items = ["Cut", "Copy", MENU_SEP, "Select All"];
        assert_eq!(menu_step(&items, None, true), Some(0));
        assert_eq!(menu_step(&items, None, false), Some(3));
        assert_eq!(menu_step(&items, Some(1), true), Some(3));
        assert_eq!(menu_step(&items, Some(3), false), Some(1));
        assert_eq!(menu_step(&items, Some(3), true), Some(0));
        assert_eq!(menu_step(&[MENU_SEP], None, true), None);
    }

    #[test]
    fn the_editor_menu_shows_the_editors_own_keys() {
        use crate::editor::{EdCopy, EdGotoDef, EdToggleComment};
        let defs = keymap(MAC).1;
        let p = if MAC { "⌘" } else { "Ctrl+" };
        assert_eq!(editor_shortcut(&defs, &EdCopy), format!("{p}C"));
        assert_eq!(editor_shortcut(&defs, &EdToggleComment), format!("{p}/"));
        assert_eq!(editor_shortcut(&defs, &EdGotoDef), "F12");
    }

    #[test]
    fn menu_labels_carry_their_shortcut() {
        assert_eq!(split_shortcut("Zoom In   Ctrl+="), ("Zoom In", Some("Ctrl+=")));
        assert_eq!(split_shortcut("Reset Layout"), ("Reset Layout", None));
        assert_eq!(split_shortcut("Go to Definition   "), ("Go to Definition   ", None));
    }

    #[test]
    fn the_tab_strip_follows_the_active_tab() {
        // First frame, another tab activated, tabs opened or closed: bring the
        // active tab into view. Otherwise leave the user's own scrolling alone.
        assert!(tab_strip_should_scroll(None, 0, 3));
        assert!(!tab_strip_should_scroll(Some((2, 5)), 2, 5));
        assert!(tab_strip_should_scroll(Some((2, 5)), 3, 5));
        assert!(tab_strip_should_scroll(Some((2, 5)), 2, 6));
        assert!(tab_strip_should_scroll(Some((2, 5)), 2, 4));
    }

    #[test]
    fn tab_strip_overflow_shows_on_the_hidden_side() {
        use gpui::{point, size};
        let b = |x: f32, w: f32| Bounds::new(point(px(x), px(0.)), size(px(w), px(28.)));
        let view = b(100., 400.); // 100..500
        let (first, last) = (b(102., 80.), b(800., 80.)); // content 102..880
        let at = |x: f32| point(px(x), px(0.));
        assert_eq!(tab_overflow(view, Some(first), Some(last), at(0.)), (false, true));
        assert_eq!(tab_overflow(view, Some(first), Some(last), at(-100.)), (true, true));
        assert_eq!(tab_overflow(view, Some(first), Some(last), at(-380.)), (true, false));
        // Everything fits; nothing laid out yet.
        assert_eq!(tab_overflow(view, Some(first), Some(b(300., 80.)), at(0.)), (false, false));
        assert_eq!(tab_overflow(view, None, None, at(0.)), (false, false));
    }

    #[test]
    fn focus_returns_to_what_is_showing() {
        let a = Tab::Editor(PathBuf::from("/w/a.py"));
        let b = Tab::Editor(PathBuf::from("/w/b.py"));
        let main = Node::leaf(1, vec![a.clone(), Tab::SearchResults, b.clone()]);
        let term = Node::leaf(2, vec![Tab::Terminal(7)]);

        // The tab that had focus is still showing: it gets focus back.
        let l = split(3, showing(main.clone(), &a), term.clone());
        assert_eq!(l.focus_target(Some(&a), None), Some(a.clone()));
        assert_eq!(l.focus_target(Some(&Tab::Terminal(7)), None), Some(Tab::Terminal(7)));

        // The editor that had focus is now behind Search Results: focus goes to
        // Search Results, the tab on screen, instead of switching tabs.
        let l = split(3, showing(main.clone(), &Tab::SearchResults), term.clone());
        assert_eq!(l.focus_target(Some(&a), None), Some(Tab::SearchResults));

        // The tab that had focus is gone (closed, or a hidden terminal):
        // whatever the hinted group shows now, else the first group's tab.
        let l = split(3, showing(main.clone(), &b), Node::leaf(2, vec![Tab::Terminal(8)]));
        assert_eq!(l.focus_target(Some(&Tab::Terminal(7)), Some(1)), Some(b.clone()));
        assert_eq!(l.focus_target(Some(&Tab::Terminal(7)), Some(2)), Some(Tab::Terminal(8)));
        assert_eq!(l.focus_target(None, None), Some(b.clone()));
        assert_eq!(l.focus_target(None, Some(99)), Some(b));
    }

    #[test]
    fn key_labels_format_per_platform() {
        assert_eq!(format_keys("cmd-shift-r", true), "⇧⌘R");
        assert_eq!(format_keys("ctrl-shift-r", false), "Ctrl+Shift+R");
        assert_eq!(format_keys("alt-cmd-s", true), "⌥⌘S");
        assert_eq!(format_keys("ctrl-minus", true), "⌃-");
        assert_eq!(format_keys("alt-left", false), "Alt+←");
        assert_eq!(format_keys("ctrl-shift-`", false), "Ctrl+Shift+`");
        assert_eq!(format_keys("shift-f12", false), "Shift+F12");
        assert_eq!(format_keys("f12", true), "F12");
    }

    /// Whether a binding with context `ctx` fires for focus inside `stack`
    /// (outermost first), the way GPUI's dispatch decides (`depth_of`).
    fn fires(ctx: &str, stack: &[&str]) -> bool {
        let pred = gpui::KeyBindingContextPredicate::parse(ctx).unwrap();
        let stack: Vec<gpui::KeyContext> = stack.iter().map(|c| gpui::KeyContext::parse(c).unwrap()).collect();
        pred.depth_of(&stack).is_some()
    }

    #[test]
    fn renaming_a_buffer_moves_its_tab_in_every_group() {
        let (old, new) = (Tab::Editor("/ws/untitled".into()), Tab::Editor("/ws/a.py".into()));
        let other = Tab::Editor("/ws/b.py".into());
        let leaf = |id, tabs: Vec<Tab>| Node { id, kind: NodeKind::Leaf { tabs, active: 0 } };
        let mut layout = Node {
            id: 0,
            kind: NodeKind::Split { dir: Dir::Row, ratio: 0.5, a: Box::new(leaf(1, vec![other.clone(), old.clone()])), b: Box::new(leaf(2, vec![old.clone()])) },
        };
        layout.retarget_tab(&old, new.clone());
        let mut tabs = vec![];
        layout.collect_tabs(&mut tabs);
        assert_eq!(tabs, [(1, other), (1, new.clone()), (2, new)]);
    }

    #[test]
    fn editor_keys_do_not_reach_the_document_from_the_find_bar() {
        let (_, defs) = keymap(false);
        let editor = ["Slate", "SlateEditor"];
        let find_input = ["Slate", "SlateEditor", "FindBar", "SlateInput"];
        let mut n = 0;
        for d in defs.iter().filter(|d| d.ctx.is_some_and(|c| c.contains("SlateEditor"))) {
            let ctx = d.ctx.unwrap();
            assert!(fires(ctx, &editor), "{} should work in the editor", d.keys);
            assert!(!fires(ctx, &find_input), "{} would edit the document from the find bar", d.keys);
            n += 1;
        }
        assert!(n > 50, "only {n} editor bindings");
        // Tab moves between the find bar's fields; Shift+Enter goes to the previous match.
        for keys in ["tab", "shift-tab", "shift-enter"] {
            let d = defs.iter().find(|d| d.keys == keys && d.ctx == Some("FindBar")).expect(keys);
            assert!(fires(d.ctx.unwrap(), &find_input), "{keys}");
        }
    }

    #[test]
    fn advertised_shortcuts_come_from_the_keymap() {
        for mac in [true, false] {
            let labels = shortcut_labels(mac);
            let get = |c: &str| labels.get(c).cloned().unwrap_or_default();
            // Every command with an action shows the key that actually runs it.
            for &c in COMMANDS {
                if command_action(c).is_some() {
                    assert!(!get(c).is_empty(), "{c} has an action but no shortcut (mac={mac})");
                }
            }
            // Regressions this replaced: ⌘T was advertised for symbols after it
            // became "new tab"; Linux showed Ctrl+- for Back, bound to Alt+←.
            let (p, back, new_term) = if mac { ("⌘", "⌃-", "⌃⇧`") } else { ("Ctrl+", "Alt+←", "Ctrl+Shift+`") };
            assert_eq!(get("File: New Untitled Tab"), format!("{p}T"));
            assert_eq!(get("Go to Symbol in Workspace"), if mac { "⇧⌘R".to_string() } else { "Ctrl+Shift+R".to_string() });
            assert_eq!(get("Go Back"), back);
            assert_eq!(get("Terminal: New Terminal"), new_term);
            // Scoped to the editor and the markdown view, still advertised.
            assert_eq!(get("Markdown: Toggle Preview"), if mac { "⇧⌘V".to_string() } else { "Ctrl+Shift+V".to_string() });
            // Welcome chips name a command; their key is that command's shortcut.
            for &(label, cmd) in WELCOME_CHIPS.iter().chain(WELCOME_CHIPS_NO_FOLDER) {
                assert!(cmd == "Commands" || COMMANDS.contains(&cmd), "chip {label}: unknown command {cmd}");
                assert!(!get(cmd).is_empty(), "chip {label} ({cmd}) has no shortcut (mac={mac})");
            }
        }
    }
}

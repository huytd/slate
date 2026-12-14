//! The code editor: a custom GPUI element drawing only visible lines (syntax colours,
//! bracket pairs, indent guides, find highlights, minimap, scrollbar), with keyboard/mouse
//! editing delegated to `Doc`. Input goes through `EntityInputHandler` (IME-safe); motions
//! and commands are actions bound in the `SlateEditor` key context (but not inside its
//! find bar, which has its own `FindBar` context).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton,
    ContentMask, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Path, PathBuilder, Pixels, Point,
    ScrollEvent, SharedString, ShapedLine, Style, Subscription, TextRun, UTF16Selection, Window,
    actions, div, fill, font, point, prelude::*, px, quad, relative, size,
};

use ropey::Rope;

use crate::doc::{Doc, FindBar, Reveal, find_all, find_matches};
use crate::input::{InputEvent, TextInput};
use crate::symbols::line_comment;
use crate::syntax::{Probe, Syntax};
use crate::theme::{Col, Theme, alpha, hex, mul_alpha};

pub const MAC: bool = cfg!(target_os = "macos");

/// The platform's primary modifier (⌘ on macOS, Ctrl elsewhere).
pub fn primary(m: &gpui::Modifiers) -> bool {
    if MAC { m.platform } else { m.control }
}

/// Per-line change markers vs the review base, from the branch diff.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Marker {
    Added,
    Modified,
    /// Lines were deleted just above this line.
    DeletedAbove,
}

#[derive(Clone)]
pub struct EditorCtx {
    pub syntax: Arc<Syntax>,
    pub theme: Theme,
    pub font_size: f32,
    pub markers: Option<Arc<HashMap<usize, Marker>>>,
    pub minimap: bool,
}

#[derive(Clone, Debug)]
pub enum EditorEvent {
    GotoDefinition(String),
    FindRefs(String),
    Changed,
    /// Right-click at this window position: the app shows the editor's menu.
    ContextMenu(Point<Pixels>),
}

/// Commands of the editor's right-click menu.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum EdMenu {
    Cut,
    Copy,
    Paste,
    GotoDef,
    FindRefs,
    ToggleComment,
    SelectAll,
}

impl gpui::EventEmitter<EditorEvent> for EditorView {}

actions!(
    slate_editor,
    [
        EdLeft,
        EdRight,
        EdSelectLeft,
        EdSelectRight,
        EdWordLeft,
        EdWordRight,
        EdSelectWordLeft,
        EdSelectWordRight,
        EdUp,
        EdDown,
        EdSelectUp,
        EdSelectDown,
        EdPageUp,
        EdPageDown,
        EdSelectPageUp,
        EdSelectPageDown,
        EdHome,
        EdEnd,
        EdSelectHome,
        EdSelectEnd,
        EdDocHome,
        EdDocEnd,
        EdSelectDocHome,
        EdSelectDocEnd,
        EdBackspace,
        EdDelete,
        EdWordBackspace,
        EdWordDelete,
        EdLineBackspace,
        EdEnter,
        EdInsertLineBelow,
        EdInsertLineAbove,
        EdTab,
        EdShiftTab,
        EdToggleComment,
        EdDeleteLine,
        EdDuplicateLine,
        EdIndentLines,
        EdOutdent,
        EdSelectLine,
        EdSelectAll,
        EdUndo,
        EdRedo,
        EdNextOccurrence,
        EdMoveLineUp,
        EdMoveLineDown,
        EdEscape,
        EdGotoDef,
        EdFindRefs,
        EdCopy,
        EdCut,
        EdPaste,
        FindNextField,
        FindPrevField,
        FindPrevMatch,
    ]
);

// ── display lines: tabs expanded, with doc-col ↔ display mappings ─────────────────────

pub struct DisplayLine {
    pub text: String,
    /// byte offset of each display char (len+1 entries)
    pub byte_of_char: Vec<usize>,
    /// doc char col of each display char (len+1; last = line char count)
    pub col_of_char: Vec<usize>,
    /// display char index of each doc col (len+1)
    pub char_of_col: Vec<usize>,
}

pub fn expand_tabs(text: &str) -> DisplayLine {
    let mut out = String::new();
    let mut byte_of_char = vec![];
    let mut col_of_char = vec![];
    let mut char_of_col = vec![];
    let mut dcol = 0usize; // display columns
    let push = |out: &mut String, byte_of_char: &mut Vec<usize>, col_of_char: &mut Vec<usize>, ch: char, col: usize| {
        byte_of_char.push(out.len());
        col_of_char.push(col);
        out.push(ch);
    };
    for (col, ch) in text.chars().enumerate() {
        char_of_col.push(byte_of_char.len());
        if ch == '\t' {
            let n = 4 - dcol % 4;
            for _ in 0..n {
                push(&mut out, &mut byte_of_char, &mut col_of_char, ' ', col);
                dcol += 1;
            }
        } else {
            push(&mut out, &mut byte_of_char, &mut col_of_char, ch, col);
            dcol += 1;
        }
    }
    char_of_col.push(byte_of_char.len());
    byte_of_char.push(out.len());
    col_of_char.push(text.chars().count());
    DisplayLine { text: out, byte_of_char, col_of_char, char_of_col }
}

impl DisplayLine {
    /// byte index in display text for a doc char col
    pub fn byte_of_col(&self, col: usize) -> usize {
        self.byte_of_char[*self.char_of_col.get(col).unwrap_or_else(|| self.char_of_col.last().unwrap_or(&0)) as usize]
    }
    /// doc col for a byte index in display text
    pub fn col_of_byte(&self, byte: usize) -> usize {
        match self.byte_of_char.binary_search(&byte) {
            Ok(i) => self.col_of_char[i.min(self.col_of_char.len() - 1)],
            Err(i) => self.col_of_char[i.saturating_sub(1).min(self.col_of_char.len() - 1)],
        }
    }
}

pub struct Metrics {
    pub line_h: f32,
    pub char_w: f32,
}

pub fn metrics(window: &mut Window, size: f32) -> Metrics {
    let run = TextRun { len: 1, font: crate::icons::mono_font(), color: hex(0xffffff), background_color: None, underline: None, strikethrough: None };
    let line = window.text_system().shape_line(SharedString::from("0"), px(size), &[run], None);
    Metrics { line_h: (size * 1.5).round(), char_w: f32::from(line.width) }
}

const TEXT_PAD: f32 = 4.0;

#[derive(Default, Clone, Copy)]
struct Rects {
    text: Option<Bounds<Pixels>>,
    minimap: Option<Bounds<Pixels>>,
    scrollbar: Option<Bounds<Pixels>>,
}

pub struct EditorView {
    pub doc: Doc,
    pub focus_handle: FocusHandle,
    last_bounds: Option<Bounds<Pixels>>,
    last_lines: Vec<ShapedLine>,
    last_displays: Vec<DisplayLine>,
    last_first: usize,
    last_gutter_w: f32,
    last_line_h: f32,
    last_char_w: f32,
    rects: Rects,
    view_lines: usize,
    selecting: bool,
    hover_pos: Option<Point<Pixels>>,
    hover_cmd: bool,
    dragging_scrollbar: bool,
    dragging_minimap: bool,
    pub find_query_input: Option<Entity<TextInput>>,
    pub find_replace_input: Option<Entity<TextInput>>,
    /// The find bar just closed while it had focus: give it back to the text.
    refocus_text: bool,
    _subs: Vec<Subscription>,
}

impl EditorView {
    pub fn new(doc: Doc, cx: &mut Context<Self>) -> Self {
        EditorView {
            doc,
            focus_handle: cx.focus_handle(),
            last_bounds: None,
            last_lines: vec![],
            last_displays: vec![],
            last_first: 0,
            last_gutter_w: 0.0,
            last_line_h: 20.0,
            last_char_w: 7.0,
            rects: Rects::default(),
            view_lines: 10,
            selecting: false,
            hover_pos: None,
            hover_cmd: false,
            dragging_scrollbar: false,
            dragging_minimap: false,
            find_query_input: None,
            find_replace_input: None,
            refocus_text: false,
            _subs: vec![],
        }
    }

    pub fn open_find(&mut self, replace: bool, cx: &mut Context<Self>) {
        let seed = self.doc.selected_text().filter(|s| !s.contains('\n') && s.len() < 200);
        let f = self.doc.find.get_or_insert_with(FindBar::default);
        if let Some(s) = seed {
            f.query = s;
        }
        f.show_replace |= replace;
        f.focus_query = true;
        f.key.0 = u64::MAX;
        if self.find_query_input.is_none() {
            let q = cx.new(|cx| {
                let mut t = TextInput::new(cx);
                t.placeholder = "Find".into();
                t
            });
            let r = cx.new(|cx| {
                let mut t = TextInput::new(cx);
                t.placeholder = "Replace".into();
                t
            });
            let sub_q = cx.subscribe(&q, |view: &mut EditorView, input, ev, cx| match ev {
                InputEvent::Enter => view.find_step(1, cx),
                InputEvent::Escape => view.close_find(cx),
                InputEvent::Changed => {
                    // The query lives in the input; paint searches for `doc.find.query`.
                    let text = input.read(cx).content.to_string();
                    if let Some(f) = view.doc.find.as_mut() {
                        f.query = text;
                    }
                    cx.notify()
                }
            });
            let sub_r = cx.subscribe(&r, |view: &mut EditorView, _, ev, cx| match ev {
                InputEvent::Enter => view.replace_one(cx),
                InputEvent::Escape => view.close_find(cx),
                InputEvent::Changed => cx.notify(),
            });
            self._subs.push(sub_q);
            self._subs.push(sub_r);
            self.find_query_input = Some(q);
            self.find_replace_input = Some(r);
        }
        // sync seeded query into the input
        if let (Some(q), Some(f)) = (&self.find_query_input, &self.doc.find) {
            let want = f.query.clone();
            if q.read(cx).content.as_ref() != want {
                q.update(cx, |t, cx| t.set_content(want, cx));
            }
        }
        cx.notify();
    }

    pub fn style_find_inputs(&self, th: &Theme, cx: &mut Context<Self>) {
        for input in self.find_query_input.iter().chain(self.find_replace_input.iter()) {
            input.update(cx, |t, cx| {
                t.set_style(th.text, th.faint, th.selection, th.cursor, 13.0, gpui::font(crate::icons::UI_FAMILY).family);
                cx.notify();
            });
        }
    }

    fn close_find(&mut self, cx: &mut Context<Self>) {
        self.doc.find = None;
        self.refocus_text = true;
        cx.notify();
    }

    fn find_step(&mut self, step: i32, cx: &mut Context<Self>) {
        let Some(f) = self.doc.find.as_mut() else { return };
        let n = f.matches.len();
        if n == 0 {
            return;
        }
        f.current = ((f.current as i64 + step as i64).rem_euclid(n as i64)) as usize;
        let (a, b) = f.matches[f.current];
        self.doc.select(a, b);
        self.doc.reveal = Some(Reveal::Center);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn replace_one(&mut self, cx: &mut Context<Self>) {
        let rep = self.find_replace_input.as_ref().map(|i| i.read(cx).content.to_string()).unwrap_or_default();
        let cur = self.doc.find.as_ref().and_then(|f| f.matches.get(f.current).copied());
        if let Some((a, b)) = cur {
            self.doc.replace_range(a, b, &rep);
            self.doc.cursor = a + rep.chars().count();
            self.doc.anchor = None;
            if let Some(f) = self.doc.find.as_mut() {
                f.key.0 = u64::MAX;
            }
            self.find_step(0, cx);
        }
    }

    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let rep = self.find_replace_input.as_ref().map(|i| i.read(cx).content.to_string()).unwrap_or_default();
        let (q, case) = match &self.doc.find {
            Some(f) => (f.query.clone(), f.case),
            None => return,
        };
        if q.is_empty() {
            return;
        }
        let n = self.doc.replace_all(&q, &rep, case);
        self.doc.message = Some(format!("Replaced {n} occurrences"));
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    // ── layout helpers (mirror the egui editor) ───────────────────────────────────

    fn x_of(&self, line: usize, col: usize) -> f32 {
        if col == 0 || line < self.last_first || line >= self.last_first + self.last_lines.len() {
            // approximate before the first paint / off-screen
            let disp = self.last_displays.get(line.wrapping_sub(self.last_first));
            if let Some(d) = disp {
                return d.char_of_col.get(col).copied().unwrap_or(0) as f32 * self.last_char_w;
            }
            return col as f32 * self.last_char_w;
        }
        let k = line - self.last_first;
        self.last_lines[k].x_for_index(self.last_displays[k].byte_of_col(col)).into()
    }

    fn col_at(&self, line: usize, x: f32) -> usize {
        let k = line.wrapping_sub(self.last_first);
        match self.last_lines.get(k) {
            Some(shaped) => {
                let byte = shaped.closest_index_for_x(px(x.max(0.0)));
                self.last_displays[k].col_of_byte(byte).min(self.doc.line_len(line))
            }
            None => ((x / self.last_char_w).floor().max(0.0) as usize).min(self.doc.line_len(line)),
        }
    }

    fn pos_to_char(&self, p: Point<Pixels>) -> usize {
        let Some(text_rect) = self.rects.text else { return self.doc.cursor };
        let line = (((f32::from(p.y - text_rect.top()) + self.doc.scroll_y) / self.last_line_h).floor().max(0.0) as usize)
            .min(self.doc.rope.len_lines().saturating_sub(1));
        let x = f32::from(p.x - text_rect.left()) + self.doc.scroll_x - TEXT_PAD;
        self.doc.rope.line_to_char(line) + self.col_at(line, x)
    }

    fn vertical(&mut self, delta: isize, extend: bool) {
        let (line, col) = self.doc.line_col();
        let want = self.doc.want_x.unwrap_or_else(|| self.x_of(line, col));
        let n = self.doc.rope.len_lines() as isize;
        let target = line as isize + delta;
        let pos = if target < 0 {
            0
        } else if target >= n {
            self.doc.rope.len_chars()
        } else {
            let t = target as usize;
            self.doc.rope.line_to_char(t) + self.col_at(t, want)
        };
        self.doc.set_cursor(pos, extend);
        self.doc.want_x = Some(want);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    // ── mouse ────────────────────────────────────────────────────────────────────

    /// Right-click: the caret moves to the click unless it is inside the
    /// selection (so the menu acts on what was clicked), then the app opens
    /// the editor's menu there.
    fn on_right_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        let p = ev.position;
        if self.rects.scrollbar.is_some_and(|r| r.contains(&p)) || self.rects.minimap.is_some_and(|r| r.contains(&p)) {
            return;
        }
        let c = self.pos_to_char(p);
        if !self.doc.selection().is_some_and(|(a, b)| a <= c && c <= b) {
            self.doc.set_cursor(c, false);
            self.doc.want_x = None;
            self.changed(cx);
        }
        cx.emit(EditorEvent::ContextMenu(p));
    }

    /// Run a command picked from the editor's menu.
    pub fn menu_command(&mut self, cmd: EdMenu, cx: &mut Context<Self>) {
        match cmd {
            EdMenu::Cut => self.copy_selection(cx, true),
            EdMenu::Copy => self.copy_selection(cx, false),
            EdMenu::Paste => {
                if !self.doc.read_only
                    && let Some(item) = cx.read_from_clipboard().and_then(|i| i.text())
                {
                    self.doc.insert(&item.replace("\r\n", "\n"));
                    self.doc.seal();
                    self.changed(cx);
                }
            }
            EdMenu::GotoDef | EdMenu::FindRefs => {
                if let Some(w) = self.doc.word_string_at(self.doc.cursor) {
                    cx.emit(if cmd == EdMenu::GotoDef { EditorEvent::GotoDefinition(w) } else { EditorEvent::FindRefs(w) });
                }
            }
            EdMenu::ToggleComment => {
                if !self.doc.read_only {
                    let p = line_comment(&self.doc.path.clone());
                    self.doc.toggle_comment(p);
                    self.changed(cx);
                }
            }
            EdMenu::SelectAll => {
                let n = self.doc.rope.len_chars();
                self.doc.select(0, n);
                self.doc.reveal = None;
                self.changed(cx);
            }
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        let p = ev.position;
        // scrollbar / minimap grip
        if let Some(sb) = self.rects.scrollbar
            && sb.contains(&p)
        {
            self.dragging_scrollbar = true;
            self.scrollbar_to(p);
            cx.notify();
            return;
        }
        if let Some(mm) = self.rects.minimap
            && mm.contains(&p)
        {
            self.dragging_minimap = true;
            self.minimap_to(p);
            cx.notify();
            return;
        }
        let c = self.pos_to_char(p);
        if ev.click_count >= 3 {
            let line = self.doc.rope.char_to_line(c);
            let a = self.doc.rope.line_to_char(line);
            let b = if line + 1 < self.doc.rope.len_lines() { self.doc.rope.line_to_char(line + 1) } else { self.doc.rope.len_chars() };
            self.doc.select(a, b);
        } else if ev.click_count == 2 {
            if let Some((a, b)) = self.doc.word_at(c) {
                self.doc.select(a, b);
            }
        } else if primary(&ev.modifiers) && !ev.modifiers.shift {
            self.doc.set_cursor(c, false);
            if let Some(w) = self.doc.word_string_at(c) {
                cx.emit(EditorEvent::GotoDefinition(w));
            }
        } else {
            self.doc.set_cursor(c, ev.modifiers.shift);
        }
        self.doc.want_x = None;
        self.selecting = true;
        self.changed(cx);
    }

    /// The jumpable word under the cursor while the primary modifier is held (Cmd on macOS).
    pub fn hover_is_link(&self) -> bool {
        self.hover_cmd && self.hover_word().is_some()
    }

    fn hover_word(&self) -> Option<(usize, usize)> {
        if !self.hover_cmd {
            return None;
        }
        let p = self.hover_pos?;
        Some(self.doc.word_at(self.pos_to_char(p))?)
    }

    fn on_mouse_exit(&mut self, _ev: &gpui::MouseExitEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.hover_pos.is_some() {
            self.hover_pos = None;
            if self.hover_cmd {
                cx.notify();
            }
        }
    }

    fn on_modifiers_changed(&mut self, ev: &gpui::ModifiersChangedEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let cmd = primary(&ev.modifiers);
        if cmd != self.hover_cmd {
            self.hover_cmd = cmd;
            cx.notify();
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let p = ev.position;
        // track Cmd-hover link state (underline + pointing-hand cursor) even when not selecting
        {
            let before = (self.hover_cmd, self.hover_word());
            self.hover_pos = Some(p);
            self.hover_cmd = primary(&ev.modifiers);
            let after = (self.hover_cmd, self.hover_word());
            if before != after {
                cx.notify();
            }
        }
        if self.dragging_scrollbar {
            self.scrollbar_to(p);
            cx.notify();
            return;
        }
        if self.dragging_minimap {
            self.minimap_to(p);
            cx.notify();
            return;
        }
        if !self.selecting {
            return;
        }
        let c = self.pos_to_char(p);
        if self.doc.anchor.is_none() {
            self.doc.anchor = Some(self.doc.cursor);
        }
        self.doc.cursor = c;
        self.doc.reveal = Some(Reveal::Minimal);
        if let Some(tr) = self.rects.text {
            if p.y < tr.top() {
                self.doc.scroll_y -= self.last_line_h;
            } else if p.y > tr.bottom() {
                self.doc.scroll_y += self.last_line_h;
            }
        }
        self.changed(cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
        self.dragging_scrollbar = false;
        self.dragging_minimap = false;
    }

    fn on_scroll_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(self.last_line_h));
        self.doc.scroll_y -= f32::from(d.y);
        self.doc.scroll_x -= f32::from(d.x);
        cx.notify();
    }

    fn scrollbar_to(&mut self, p: Point<Pixels>) {
        let (Some(sb), Some(tr)) = (self.rects.scrollbar, self.rects.text) else { return };
        let n_lines = self.doc.rope.len_lines().max(1);
        let max_y = ((n_lines as f32 - 3.0).max(0.0)) * self.last_line_h;
        let total = max_y + f32::from(tr.bottom() - tr.top());
        let h = (f32::from(tr.bottom() - tr.top()) / total * f32::from(sb.bottom() - sb.top())).max(24.0);
        let frac = ((f32::from(p.y - sb.top()) - h / 2.0) / (f32::from(sb.bottom() - sb.top()) - h).max(1.0)).clamp(0.0, 1.0);
        self.doc.scroll_y = frac * max_y;
    }

    fn minimap_to(&mut self, p: Point<Pixels>) {
        let Some(mm) = self.rects.minimap else { return };
        let n = self.doc.rope.len_lines().max(1);
        let cap = (f32::from(mm.bottom() - mm.top()) / MM_LINE_H).floor().max(1.0) as usize;
        let max_y = ((n as f32 - 3.0).max(0.0)) * self.last_line_h;
        let mm_first = minimap_first(n, cap, self.doc.scroll_y, max_y);
        self.doc.scroll_y = minimap_scroll_for(f32::from(p.y - mm.top()), mm_first, self.view_lines, self.last_line_h, max_y);
    }

    // ── keyboard actions (ported key_press) ──────────────────────────────────────

    fn act_left(&mut self, extend: bool, cx: &mut Context<Self>) {
        if let (Some((a, _)), false) = (self.doc.selection(), extend) {
            self.doc.set_cursor(a, false);
        } else {
            let p = self.doc.cursor.saturating_sub(1);
            self.doc.set_cursor(p, extend);
        }
        self.doc.want_x = None;
        self.changed(cx);
    }

    fn act_right(&mut self, extend: bool, cx: &mut Context<Self>) {
        if let (Some((_, b)), false) = (self.doc.selection(), extend) {
            self.doc.set_cursor(b, false);
        } else {
            let p = self.doc.cursor + 1;
            self.doc.set_cursor(p, extend);
        }
        self.doc.want_x = None;
        self.changed(cx);
    }

    fn act_word_left(&mut self, extend: bool, cx: &mut Context<Self>) {
        let p = self.doc.word_left(self.doc.cursor);
        self.doc.set_cursor(p, extend);
        self.doc.want_x = None;
        self.changed(cx);
    }

    fn act_word_right(&mut self, extend: bool, cx: &mut Context<Self>) {
        let p = self.doc.word_right(self.doc.cursor);
        self.doc.set_cursor(p, extend);
        self.doc.want_x = None;
        self.changed(cx);
    }

    fn act_home(&mut self, extend: bool, cx: &mut Context<Self>) {
        self.doc.home(extend);
        self.changed(cx);
    }

    fn act_end(&mut self, extend: bool, cx: &mut Context<Self>) {
        self.doc.end(extend);
        self.changed(cx);
    }

    fn act_up(&mut self, extend: bool, cx: &mut Context<Self>) {
        self.vertical(-1, extend);
        self.changed(cx);
    }

    fn act_down(&mut self, extend: bool, cx: &mut Context<Self>) {
        self.vertical(1, extend);
        self.changed(cx);
    }

    fn act_page(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let d = self.view_lines as isize - 2;
        self.vertical(if down { d } else { -d }, extend);
        self.doc.scroll_y += (if down { d } else { -d }) as f32 * self.last_line_h;
        self.changed(cx);
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>, cut: bool) {
        let text = match self.doc.selected_text() {
            Some(t) => t,
            None => {
                let (l, _) = self.doc.line_col();
                format!("{}\n", self.doc.line_string(l))
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut && !self.doc.read_only {
            if self.doc.selection().is_some() {
                self.doc.backspace(false);
            } else {
                self.doc.delete_line();
            }
            self.doc.seal();
            self.changed(cx);
        }
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// ── IME ─────────────────────────────────────────────────────────────────────────

// The platform speaks UTF-16 offsets. Convert through the rope's indexes
// (O(log n)); every input-handler call runs on each keystroke, and copying the
// document to a String here made typing in a large file stall.

/// Char index -> UTF-16 offset, clamped to the end of the document.
pub(crate) fn char_to_utf16(rope: &Rope, ch: usize) -> usize {
    rope.char_to_utf16_cu(ch.min(rope.len_chars()))
}

/// UTF-16 offset -> char index, clamped to the end of the document. An offset
/// inside a surrogate pair maps to the char it belongs to.
pub(crate) fn utf16_to_char(rope: &Rope, u: usize) -> usize {
    rope.utf16_cu_to_char(u.min(rope.len_utf16_cu()))
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let rope = &self.doc.rope;
        let a = utf16_to_char(rope, range_utf16.start);
        let b = utf16_to_char(rope, range_utf16.end).max(a);
        actual_range.replace(char_to_utf16(rope, a)..char_to_utf16(rope, b));
        Some(rope.slice(a..b).to_string())
    }

    fn selected_text_range(&mut self, _ignore: bool, _window: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        let rope = &self.doc.rope;
        // Report the whole selection (collapsed to the cursor when there is
        // none), so platform text input replaces exactly what the user sees.
        let range = match self.doc.selection() {
            Some((a, b)) => char_to_utf16(rope, a)..char_to_utf16(rope, b),
            None => {
                let u = char_to_utf16(rope, self.doc.cursor);
                u..u
            }
        };
        let reversed = self.doc.anchor.is_some_and(|a| a > self.doc.cursor);
        Some(UTF16Selection { range, reversed })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        log::debug!(target: "slate::frame", "input {new_text:?}");
        if self.doc.read_only {
            return;
        }
        let (a, b) = match &range_utf16 {
            Some(r) => (utf16_to_char(&self.doc.rope, r.start), utf16_to_char(&self.doc.rope, r.end)),
            None => match self.doc.selection() {
                Some(sel) => sel,
                None => {
                    let c = self.doc.cursor.min(self.doc.rope.len_chars());
                    (c, c)
                }
            },
        };
        let clean: String = new_text.chars().filter(|c| *c != '\r').collect();
        let mut chars = clean.chars();
        if range_utf16.is_none() && self.doc.selection().is_none() && a == b && a == self.doc.cursor {
            if let (Some(c), None) = (chars.next(), chars.next()) {
                self.doc.type_char(c);
                self.changed(cx);
                return;
            }
        }
        self.doc.replace_range(a, b, &clean);
        self.doc.cursor = a + clean.chars().count();
        self.doc.anchor = None;
        self.doc.reveal = Some(Reveal::Minimal);
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let ch = utf16_to_char(&self.doc.rope, range_utf16.start);
        let (line, col) = {
            let l = self.doc.rope.char_to_line(ch.min(self.doc.rope.len_chars()));
            (l, ch - self.doc.rope.line_to_char(l))
        };
        let x = self.rects.text.map(|t| t.left()).unwrap_or(bounds.left()) + px(TEXT_PAD + self.x_of(line, col) - self.doc.scroll_x);
        let y = self.rects.text.map(|t| t.top()).unwrap_or(bounds.top()) + px(line as f32 * self.last_line_h - self.doc.scroll_y);
        Some(Bounds::new(point(x.max(bounds.left()), y.max(bounds.top())), size(px(2.0), px(self.last_line_h))))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        let ch = self.pos_to_char(point);
        Some(char_to_utf16(&self.doc.rope, ch))
    }
}

// ── element ─────────────────────────────────────────────────────────────────────

struct Prepared {
    first: usize,
    last: usize,
    y0: f32,
    x0: f32,
    gutter_w: f32,
    text_rect: Bounds<Pixels>,
    mm_rect: Option<Bounds<Pixels>>,
    sb_rect: Bounds<Pixels>,
    max_y: f32,
    cur_line: usize,
    cur_col: usize,
    sel: Option<(usize, usize)>,
    needle: Option<String>,
    texts: Vec<String>,
    displays: Vec<DisplayLine>,
    hl_work: bool,
    flash_alpha: Option<f32>,
    link_word: Option<(usize, usize)>,
}

impl EditorView {
    fn prepare(&mut self, ctx: &EditorCtx, bounds: Bounds<Pixels>, m: &Metrics, has_focus: bool) -> Prepared {
        // computed before the &mut doc borrow below, from last frame's rects (like mouse hit-testing)
        let link_word = self.hover_word();
        let doc = &mut self.doc;
        let n_lines = doc.rope.len_lines().max(1);
        let digits = n_lines.to_string().len().max(3);
        let gutter_w = digits as f32 * m.char_w + 34.0;
        let show_minimap = ctx.minimap && f32::from(bounds.right() - bounds.left()) > 520.0;
        let mm_w = if show_minimap { MM_W } else { 0.0 };
        let sb_w = 12.0;
        let text_rect = Bounds::from_corners(
            point(bounds.left() + px(gutter_w), bounds.top()),
            point(bounds.right() - px(mm_w + sb_w), bounds.bottom()),
        );
        let mm_rect = show_minimap.then_some(Bounds::from_corners(
            point(text_rect.right(), bounds.top()),
            point(bounds.right() - px(sb_w), bounds.bottom()),
        ));
        let sb_rect = Bounds::from_corners(point(bounds.right() - px(sb_w), bounds.top()), bounds.bottom_right());
        let view_lines = (f32::from(text_rect.bottom() - text_rect.top()) / m.line_h).floor().max(1.0) as usize;
        self.view_lines = view_lines;
        self.rects = Rects { text: Some(text_rect), minimap: mm_rect, scrollbar: Some(sb_rect) };
        self.last_bounds = Some(bounds);
        self.last_line_h = m.line_h;
        self.last_char_w = m.char_w;
        self.last_gutter_w = gutter_w;

        let max_y = ((n_lines as f32 - 3.0).max(0.0)) * m.line_h;
        let max_x = (doc.longest_line() as f32 * m.char_w - f32::from(text_rect.right() - text_rect.left()) * 0.6).max(0.0);

        // find matches (+ jump on query change), ported from the egui editor
        let from = doc.selection().map(|(a, _)| a).unwrap_or(doc.cursor);
        let mut jump_to: Option<(usize, usize)> = None;
        if let Some(f) = &mut doc.find {
            let key = (doc.version, f.query.clone(), f.case);
            if f.key != key {
                let query_changed = f.key.1 != key.1 || f.key.2 != key.2;
                (f.matches, f.current) = find_matches(&doc.rope, &f.query, f.case, from, 20_000);
                f.key = key;
                if query_changed {
                    jump_to = f.matches.get(f.current).copied();
                }
            }
        }
        if let Some((a, b)) = jump_to {
            doc.anchor = Some(a);
            doc.cursor = b;
            doc.reveal = Some(Reveal::Center);
        }

        if let Some(rev) = doc.reveal.take() {
            let (line, col) = doc.line_col();
            let y = line as f32 * m.line_h;
            let h = f32::from(text_rect.bottom() - text_rect.top());
            match rev {
                Reveal::Center => {
                    if y < doc.scroll_y || y + m.line_h > doc.scroll_y + h {
                        doc.scroll_y = y - h / 3.0;
                    }
                }
                Reveal::Minimal => {
                    let margin = (m.line_h * 3.0).min(h / 3.0);
                    if y < doc.scroll_y + margin {
                        doc.scroll_y = y - margin;
                    } else if y + m.line_h > doc.scroll_y + h - margin {
                        doc.scroll_y = y + m.line_h - h + margin;
                    }
                }
            }
            // cursor x via the (approximate) monospace advance of the expanded line
            let disp = expand_tabs(&doc.line_string(line));
            let x = *disp.char_of_col.get(col).unwrap_or(&0) as f32 * m.char_w;
            let w = f32::from(text_rect.right() - text_rect.left()) - 8.0;
            if x < doc.scroll_x + m.char_w * 4.0 {
                doc.scroll_x = (x - m.char_w * 4.0).max(0.0);
            } else if x > doc.scroll_x + w - m.char_w * 6.0 {
                doc.scroll_x = x - w + m.char_w * 6.0;
            }
        }
        doc.scroll_y = doc.scroll_y.clamp(0.0, max_y);
        doc.scroll_x = doc.scroll_x.clamp(0.0, max_x);
        let _ = has_focus;

        let first = (doc.scroll_y / m.line_h).floor() as usize;
        let last = (first + view_lines + 2).min(n_lines);
        let y0 = f32::from(bounds.top()) - (doc.scroll_y - first as f32 * m.line_h);
        let x0 = f32::from(text_rect.left()) + TEXT_PAD - doc.scroll_x;
        let (cur_line, cur_col) = doc.line_col();
        let sel = doc.selection();
        let needle: Option<String> = match sel {
            Some((a, b)) if b - a <= 200 && doc.rope.char_to_line(a) == doc.rope.char_to_line(b) => Some(doc.rope.slice(a..b).to_string()),
            Some(_) => None,
            None => doc.word_string_at(doc.cursor),
        }
        .filter(|s| !s.trim().is_empty());
        // sync find input contents into the doc (query/replace text lives in the inputs)
        let texts: Vec<String> = (first..last).map(|l| doc.line_string(l)).collect();
        let displays: Vec<DisplayLine> = texts.iter().map(|t| expand_tabs(t)).collect();
        let flash_alpha = doc.flash.and_then(|(l, t)| {
            let e = t.elapsed();
            (e < Duration::from_millis(900) && (first..last).contains(&l)).then(|| (1.0 - e.as_secs_f32() / 0.9).clamp(0.0, 1.0))
        });
        let hl_work = doc.hl.work(ctx.syntax.as_ref(), &doc.path, &doc.rope, Duration::from_millis(4));
        Prepared {
            first,
            last,
            y0,
            x0,
            gutter_w,
            text_rect,
            mm_rect,
            sb_rect,
            max_y,
            cur_line,
            cur_col,
            sel,
            needle,
            texts,
            displays,
            hl_work,
            flash_alpha,
            link_word,
        }
    }
}

struct EditorElement {
    view: Entity<EditorView>,
    ctx: EditorCtx,
}

struct ElemPrepaint {
    quads: Vec<PaintQuad>,
    paths: Vec<(Path, Hsla)>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    over_quads: Vec<PaintQuad>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = ElemPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        style.flex_grow = 1.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let th = self.ctx.theme.clone();
        let font_size = self.ctx.font_size;
        let m = metrics(window, font_size);
        let mono = crate::icons::mono_font();
        let has_focus = self.view.read(cx).focus_handle.is_focused(window);

        // read-only placeholder
        let read_only_msg = {
            let v = self.view.read(cx);
            if v.doc.read_only { v.doc.message.clone() } else { None }
        };
        if let Some(msg) = read_only_msg {
            let run = TextRun { len: msg.len(), font: font(crate::icons::UI_FAMILY), color: th.dim, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(msg), px(14.0), &[run], None);
            let w = shaped.width;
            let origin = point(bounds.center().x - w / 2.0, bounds.center().y - px(font_size * 0.7));
            self.view.update(cx, |v, _| {
                v.rects = Rects { text: Some(bounds), minimap: None, scrollbar: None };
                v.last_bounds = Some(bounds);
            });
            return ElemPrepaint {
                quads: vec![fill(bounds, th.bg)],
                paths: vec![],
                lines: vec![(origin, shaped)],
                over_quads: vec![],
            };
        }

        // Per-frame phase timings: RUST_LOG=slate::frame=debug
        let trace = log::log_enabled!(target: "slate::frame", log::Level::Debug);
        let t_start = std::time::Instant::now();
        let prep = self.view.update(cx, |v, _cx| v.prepare(&self.ctx, bounds, &m, has_focus));
        let t_prepare = t_start.elapsed();
        let th2 = &th;
        let mut quads: Vec<PaintQuad> = vec![fill(bounds, th.bg)];
        let mut paths: Vec<(Path, Hsla)> = vec![];
        let mut draw_lines: Vec<(Point<Pixels>, ShapedLine)> = vec![];
        let mut over_quads: Vec<PaintQuad> = vec![];

        let (toks, probe, _comment) = {
            let v = self.view.update(cx, |v, _| {
                let comment = line_comment(&v.doc.path);
                let probe = self.ctx.syntax.probe();
                let toks = v.doc.hl.get(self.ctx.syntax.as_ref(), &v.doc.path.clone(), &v.doc.rope.clone(), prep.first, prep.last);
                (toks, probe, comment)
            });
            v
        };
        let semantic = toks.iter().any(|t| t.is_some());
        let depths = {
            let cpath = self.view.read(cx).doc.path.clone();
            let comment = line_comment(&cpath);
            self.view.update(cx, |v, _| v.doc.bracket_depths(comment, prep.first, prep.last))
        };

        let unit = {
            let v = self.view.read(cx);
            v.doc.indent_unit()
        };
        let unit_cols = if unit == "\t" { 4 } else { unit.len().max(1) };
        let n_lines = self.view.read(cx).doc.rope.len_lines().max(1);

        let indent_of = |s: &str| -> Option<usize> {
            if s.trim().is_empty() {
                return None;
            }
            Some(s.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { unit_cols } else { 1 }).sum())
        };
        let mut indents: Vec<usize> = vec![0; prep.texts.len()];
        let mut next_indent = {
            let v = self.view.read(cx);
            let mut l = prep.last;
            let mut val = 0;
            while l < n_lines && l < prep.last + 200 {
                if let Some(i) = indent_of(&v.doc.line_string(l)) {
                    val = i;
                    break;
                }
                l += 1;
            }
            val
        };
        for k in (0..prep.texts.len()).rev() {
            match indent_of(&prep.texts[k]) {
                Some(i) => {
                    indents[k] = i;
                    next_indent = i;
                }
                None => indents[k] = next_indent,
            }
        }
        let cur_indent = if (prep.first..prep.last).contains(&prep.cur_line) { indents[prep.cur_line - prep.first] } else { 0 };

        let find_matches: Vec<(usize, usize)> = {
            let v = self.view.read(cx);
            match &v.doc.find {
                Some(f) => f.matches.iter().enumerate().map(|(i, &(a, b))| (i, a, b)).map(|(i, a, b)| {
                    let _ = i;
                    (a, b)
                }).collect(),
                None => vec![],
            }
        };
        let find_current = self.view.read(cx).doc.find.as_ref().map(|f| f.current).unwrap_or(0);
        let link_word: Option<(usize, usize)> = {
            let v = self.view.read(cx);
            if has_focus {
                None // hover word underline needs hover pos; skipped (cursor affordance only)
            } else {
                let _ = &v;
                None
            }
        };
        let _ = link_word;

        let mut shaped_lines: Vec<ShapedLine> = Vec::with_capacity(prep.texts.len());
        for (k, line) in (prep.first..prep.last).enumerate() {
            let y = prep.y0 + k as f32 * m.line_h;
            let line_rect = Bounds::new(point(prep.text_rect.left(), px(y)), size(prep.text_rect.size.width, px(m.line_h)));
            // Inline change tint when this file is shown from the review pane.
            if let Some(mk) = self.ctx.markers.as_ref().and_then(|mm| mm.get(&line)).copied() {
                let (c, deleted) = match mk {
                    Marker::Added => (th2.git_added, false),
                    Marker::Modified => (th2.git_modified, false),
                    Marker::DeletedAbove => (th2.git_deleted, true),
                };
                quads.push(fill(line_rect, mul_alpha(c, if deleted { 0.05 } else { 0.08 })));
                if deleted {
                    quads.push(fill(
                        Bounds::new(point(line_rect.left(), line_rect.top()), size(line_rect.size.width, px(1.5))),
                        mul_alpha(c, 0.7),
                    ));
                }
            }
            let text = &prep.texts[k];
            let disp = &prep.displays[k];
            let line_start = {
                let v = self.view.read(cx);
                v.doc.rope.line_to_char(line)
            };
            let line_end = line_start + text.chars().count();

            if line == prep.cur_line && prep.sel.is_none() {
                quads.push(fill(
                    Bounds::new(point(bounds.left(), px(y)), size(bounds.right() - bounds.left() - px(12.0 + if prep.mm_rect.is_some() { 72.0 } else { 0.0 }), px(m.line_h))),
                    th2.line_hl,
                ));
            }
            if Some(line) == self.view.read(cx).doc.flash.map(|(l, _)| l)
                && let Some(a) = prep.flash_alpha
            {
                quads.push(fill(line_rect.intersect(&prep.text_rect), mul_alpha(th2.flash, a * 2.0)));
            }

            // per-char colours (doc chars), ported from egui
            let chars: Vec<char> = text.chars().collect();
            let mut cols: Vec<(Hsla, bool)> = Vec::with_capacity(chars.len());
            if let Some(Some(t)) = toks.get(k) {
                let mut byte = 0usize;
                let mut ci = 0usize;
                for &(len, tok) in t.iter() {
                    let end = byte + len as usize;
                    while ci < chars.len() && byte < end {
                        byte += chars[ci].len_utf8();
                        cols.push((tok.color, tok.italic));
                        ci += 1;
                    }
                }
            }
            cols.resize(chars.len(), (probe.fg, false));
            if semantic {
                let mut i = 0;
                while i < chars.len() {
                    if (chars[i].is_alphabetic() || chars[i] == '_') && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_')) {
                        let mut j = i;
                        while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                            j += 1;
                        }
                        if cols[i..j].iter().all(|c| c.0 == probe.fg) {
                            let word = &chars[i..j];
                            let has_lower = word.iter().any(|c| c.is_lowercase());
                            let recolor = if word.len() > 1 && !has_lower && word.iter().any(|c| c.is_alphabetic()) {
                                Some(probe.constant)
                            } else if word[0].is_uppercase() {
                                Some(probe.ty)
                            } else {
                                None
                            };
                            if let Some(c) = recolor {
                                for x in &mut cols[i..j] {
                                    x.0 = c;
                                }
                            }
                        }
                        i = j;
                    } else {
                        i += 1;
                    }
                }
            }
            let mut depth = depths.get(k).copied().unwrap_or(0) as i32;
            for (i, &ch) in chars.iter().enumerate() {
                let in_text = cols[i].0 == probe.string || cols[i].0 == probe.comment;
                if in_text {
                    continue;
                }
                match ch {
                    '(' | '[' | '{' => {
                        cols[i].0 = th2.brackets[depth.rem_euclid(3) as usize];
                        depth += 1;
                    }
                    ')' | ']' | '}' => {
                        depth -= 1;
                        cols[i].0 = th2.brackets[depth.rem_euclid(3) as usize];
                    }
                    _ => {}
                }
            }

            // shape the display (tab-expanded) text in colour runs
            let dchars: Vec<char> = disp.text.chars().collect();
            let mut runs: Vec<TextRun> = Vec::new();
            {
                let mut i = 0;
                while i < dchars.len() {
                    let dcol = disp.col_of_char[i];
                    let (c, it) = cols.get(dcol).copied().unwrap_or((probe.fg, false));
                    let mut j = i + 1;
                    while j < dchars.len() {
                        let dc = disp.col_of_char[j];
                        if cols.get(dc).copied().unwrap_or((probe.fg, false)) != (c, it) {
                            break;
                        }
                        j += 1;
                    }
                    let byte_start = disp.byte_of_char[i];
                    let byte_end = disp.byte_of_char[j];
                    runs.push(TextRun {
                        len: byte_end - byte_start,
                        font: if it { mono.clone().italic() } else { mono.clone() },
                        color: c,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                    i = j;
                }
            }
            if runs.is_empty() {
                runs.push(TextRun { len: 0, font: mono.clone(), color: probe.fg, background_color: None, underline: None, strikethrough: None });
            }
            let shaped = window.text_system().shape_line(SharedString::from(disp.text.clone()), px(font_size), &runs, None);
            let gx = |col: usize, shaped: &ShapedLine| -> f32 { f32::from(shaped.x_for_index(disp.byte_of_col(col))) };
            let span_rect = |a: usize, b: usize, extra: f32, shaped: &ShapedLine| {
                Bounds::from_corners(
                    point(px(prep.x0 + gx(a, shaped)), px(y + 1.0)),
                    point(px(prep.x0 + gx(b, shaped) + extra), px(y + m.line_h - 1.0)),
                )
            };

            // indent guides
            let levels = indents[k] / unit_cols;
            for lv in 0..levels {
                let gx_ = prep.x0 + (lv * unit_cols) as f32 * m.char_w + 0.5;
                let active = (prep.first..prep.last).contains(&prep.cur_line) && lv + 1 == cur_indent / unit_cols && indents[k] >= cur_indent;
                let c = if active { th2.indent_guide_active } else { th2.indent_guide };
                quads.push(fill(Bounds::new(point(px(gx_), px(y)), size(px(1.0), px(m.line_h))), c));
            }
            // find matches
            if !find_matches.is_empty() {
                for (i, &(a, b)) in find_matches.iter().enumerate() {
                    if b <= line_start || a > line_end {
                        continue;
                    }
                    let (ca, cb) = (a.max(line_start) - line_start, b.min(line_end) - line_start);
                    let c = if i == find_current { th2.find_current } else { th2.find_match };
                    quads.push(quad(span_rect(ca, cb, 0.0, &shaped).intersect(&prep.text_rect), px(2.0), c, px(0.0), gpui::transparent_black(), Default::default()));
                }
            }
            // occurrence highlight
            if let Some(nd) = &prep.needle
                && nd.len() <= text.len()
            {
                let whole_word = prep.sel.is_none();
                let mut from = 0;
                while let Some(off) = text[from..].find(nd.as_str()) {
                    let bs = from + off;
                    let be = bs + nd.len();
                    from = be;
                    if whole_word {
                        let pre = text[..bs].chars().next_back();
                        let post = text[be..].chars().next();
                        let w = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                        if w(pre) || w(post) {
                            continue;
                        }
                    }
                    let ca = text[..bs].chars().count();
                    let cb = ca + nd.chars().count();
                    quads.push(quad(span_rect(ca, cb, 0.0, &shaped).intersect(&prep.text_rect), px(3.0), th2.word_hl, px(0.0), gpui::transparent_black(), Default::default()));
                }
            }
            if let Some((a, b)) = prep.sel
                && a <= line_end
                && b >= line_start
            {
                let ca = a.max(line_start) - line_start;
                let cb = b.min(line_end) - line_start;
                let extends = b > line_end;
                if ca < cb || extends {
                    quads.push(quad(span_rect(ca, cb, if extends { m.char_w * 0.6 } else { 0.0 }, &shaped).intersect(&prep.text_rect), px(3.0), th2.selection, px(0.0), gpui::transparent_black(), Default::default()));
                }
            }

            draw_lines.push((point(px(prep.x0), px(y)), shaped.clone()));
            if let Some((a, b)) = prep.link_word
                && a >= line_start
                && b <= line_end
            {
                let r = span_rect(a - line_start, b - line_start, 0.0, &shaped);
                over_quads.push(fill(
                    Bounds::new(point(r.left(), px(y + m.line_h - 3.0)), size(r.size.width, px(1.5))),
                    th2.link,
                ));
            }

            if line == prep.cur_line && has_focus {
                let cx_ = prep.x0 + gx(prep.cur_col, &shaped);
                quads.push(fill(Bounds::new(point(px(cx_ - 1.0), px(y + 2.0)), size(px(2.0), px(m.line_h - 4.0))), th2.cursor));
            }

            // gutter: line number + change bar
            let num_col = if line == prep.cur_line { th2.lnum_active } else { th2.lnum };
            let num = (line + 1).to_string();
            let run = TextRun { len: num.len(), font: mono.clone(), color: num_col, background_color: None, underline: None, strikethrough: None };
            let num_shaped = window.text_system().shape_line(SharedString::from(num), px(font_size), &[run], None);
            let nx = f32::from(bounds.left()) + prep.gutter_w - 20.0 - f32::from(num_shaped.width);
            draw_lines.push((point(px(nx), px(y)), num_shaped));
            if let Some(mk) = self.ctx.markers.as_ref().and_then(|mm| mm.get(&line)).copied() {
                let bx = f32::from(bounds.left()) + prep.gutter_w - 9.0;
                match mk {
                    Marker::Added => quads.push(fill(Bounds::new(point(px(bx), px(y)), size(px(3.0), px(m.line_h))), th2.git_added)),
                    Marker::Modified => quads.push(fill(Bounds::new(point(px(bx), px(y)), size(px(3.0), px(m.line_h))), th2.git_modified)),
                    Marker::DeletedAbove => {
                        let mut b = PathBuilder::fill();
                        b.move_to(point(px(bx), px(y - 4.0)));
                        b.line_to(point(px(bx + 5.0), px(y)));
                        b.line_to(point(px(bx), px(y + 4.0)));
                        b.close();
                        if let Ok(p) = b.build() {
                            paths.push((p, th2.git_deleted));
                        }
                    }
                }
            }
            shaped_lines.push(shaped);
        }

        // top shadow once scrolled
        if self.view.read(cx).doc.scroll_y > 0.5 {
            for i in 0..6 {
                let a = (1.0 - i as f32 / 6.0) * 40.0 / 255.0;
                quads.push(fill(
                    Bounds::new(point(bounds.left(), bounds.top() + px(i as f32)), size(bounds.size.width, px(1.0))),
                    mul_alpha(hex(0x000000), a),
                ));
            }
        }

        // minimap
        let t_lines = t_start.elapsed();
        if let Some(mm) = prep.mm_rect {
            self.minimap_paint(&mut quads, cx, mm, &toks, &probe);
        }
        let t_minimap = t_start.elapsed();

        // scrollbar
        {
            let sb = prep.sb_rect;
            let total = prep.max_y + f32::from(prep.text_rect.bottom() - prep.text_rect.top());
            if total > f32::from(prep.text_rect.bottom() - prep.text_rect.top()) + 1.0 {
                let h = (f32::from(prep.text_rect.bottom() - prep.text_rect.top()) / total * f32::from(sb.bottom() - sb.top())).max(24.0);
                let t = self.view.read(cx).doc.scroll_y / prep.max_y.max(1.0);
                let thumb = Bounds::new(
                    point(sb.left() + px(1.0), sb.top() + px(t * (f32::from(sb.bottom() - sb.top()) - h))),
                    size(sb.size.width - px(2.0), px(h)),
                );
                let mark = |line: usize, col: Col, x0: f32, w: f32, quads: &mut Vec<PaintQuad>| {
                    let yy = f32::from(sb.top()) + line as f32 / n_lines as f32 * f32::from(sb.bottom() - sb.top());
                    quads.push(fill(Bounds::new(point(px(x0), px(yy)), size(px(w), px(2.0))), col));
                };
                if let Some(mm) = &self.ctx.markers {
                    let kind = |mk: &Marker| match mk {
                        Marker::Added => 0u8,
                        Marker::Modified => 1,
                        Marker::DeletedAbove => 2,
                    };
                    let sb_h = f32::from(sb.bottom() - sb.top());
                    for (k, r0, r1) in scrollbar_mark_runs(mm.iter().map(|(&l, mk)| (l, kind(mk))), n_lines, sb_h) {
                        let c = [th2.git_added, th2.git_modified, th2.git_deleted][k as usize];
                        let y = f32::from(sb.top()) + r0 as f32;
                        let h = (r1 - r0) as f32 + 2.0;
                        quads.push(fill(Bounds::new(point(sb.left() + px(1.0), px(y)), size(px(3.0), px(h))), mul_alpha(c, 0.8)));
                    }
                }
                if !find_matches.is_empty() {
                    let v = self.view.read(cx);
                    for &(a, _) in find_matches.iter().take(2000) {
                        mark(v.doc.rope.char_to_line(a), mul_alpha(th2.yellow, 0.7), f32::from(sb.left()) + 4.0, 4.0, &mut quads);
                    }
                }
                mark(prep.cur_line, mul_alpha(th2.text, 0.6), f32::from(sb.left()) + 1.0, f32::from(sb.size.width) - 2.0, &mut quads);
                let thumb_c = if th2.dark { mul_alpha(hex(0xffffff), 34.0 / 255.0) } else { mul_alpha(hex(0x000000), 17.0 / 255.0) };
                quads.push(fill(thumb, thumb_c));
            }
        }

        // remember for mouse handling
        self.view.update(cx, |v, _| {
            v.last_lines = shaped_lines;
            v.last_displays = prep.displays;
            v.last_first = prep.first;
        });

        if prep.hl_work || prep.flash_alpha.is_some() {
            // ask for another frame soon (flash decay / highlight catch-up)
            let view = self.view.clone();
            window.spawn(cx, async move |cx| {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let _ = cx.update(|_window, cx| {
                    let _ = view.update(cx, |_, cx| cx.notify());
                });
            }).detach();
        }

        if trace {
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            log::debug!(
                target: "slate::frame",
                "editor prepaint {:.2}ms: prepare {:.2} | lines {:.2} | minimap {:.2} | rest {:.2} | quads {} hl_work {}",
                ms(t_start.elapsed()),
                ms(t_prepare),
                ms(t_lines - t_prepare),
                ms(t_minimap - t_lines),
                ms(t_start.elapsed() - t_minimap),
                quads.len(),
                prep.hl_work
            );
        }
        ElemPrepaint { quads, paths, lines: draw_lines, over_quads }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.handle_input(&self.view.read(cx).focus_handle.clone(), ElementInputHandler::new(bounds, self.view.clone()), cx);
        for q in &prepaint.quads {
            window.paint_quad(q.clone());
        }
        for (p, c) in &prepaint.paths {
            window.paint_path(p.clone(), *c);
        }
        let line_h = px(self.ctx.font_size * 1.5);
        // Clip glyph painting so long lines cannot bleed over the minimap.
        let clip_right = self
            .view
            .read(cx)
            .rects
            .minimap
            .map(|mm| mm.left())
            .unwrap_or(bounds.right());
        let clip = Bounds::from_corners(point(bounds.left(), bounds.top()), point(clip_right, bounds.bottom()));
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            for (origin, line) in &prepaint.lines {
                let _ = line.paint(*origin, line_h, gpui::TextAlign::Left, None, window, cx);
            }
            for q in &prepaint.over_quads {
                window.paint_quad(q.clone());
            }
        });
    }
}

impl EditorElement {
    fn minimap_paint(&self, quads: &mut Vec<PaintQuad>, cx: &mut App, r: Bounds<Pixels>, toks: &[Option<crate::syntax::LineToks>], probe: &Probe) {
        let th = &self.ctx.theme;
        let (n, last_line_h, scroll_y, view_lines, last_first) = {
            let v = self.view.read(cx);
            (v.doc.rope.len_lines().max(1), v.last_line_h, v.doc.scroll_y, v.view_lines, v.last_first)
        };
        let cap = (f32::from(r.bottom() - r.top()) / MM_LINE_H).floor().max(1.0) as usize;
        let max_y = ((n as f32 - 3.0).max(0.0)) * last_line_h.max(1.0);
        let mm_first = minimap_first(n, cap, scroll_y, max_y);
        let mm_last = (mm_first + cap).min(n);
        let local_toks = if mm_first == last_first {
            toks.to_vec()
        } else {
            // Stale tokens are fine at 2px a line; exact ones arrive with background work.
            self.view.update(cx, |v, _| v.doc.hl.get_display(self.ctx.syntax.as_ref(), &v.doc.path.clone(), &v.doc.rope.clone(), mm_first, mm_last))
        };
        // Changed lines first, across the full width, so the text stays on top.
        if let Some(mm) = &self.ctx.markers {
            for (k, l) in (mm_first..mm_last).enumerate() {
                if let Some(&mk) = mm.get(&l) {
                    quads.push(minimap_band_quad(minimap_band_for(mk, th), r, f32::from(r.top()) + k as f32 * MM_LINE_H));
                }
            }
        }
        for (k, l) in (mm_first..mm_last).enumerate() {
            let y = f32::from(r.top()) + k as f32 * MM_LINE_H;
            let text = self.view.read(cx).doc.line_string(l);
            minimap_text(quads, r, y, &text, local_toks.get(k).and_then(|t| t.as_ref()), probe.fg);
        }
        let first = (scroll_y / last_line_h.max(1.0)).floor() as usize;
        quads.push(minimap_slider(r, first, mm_first, view_lines, th));
    }
}

// ── wrapper element used by the app shell ─────────────────────────────────────────

/// The editor pane: focusable wrapper + custom element + find bar overlay.
pub fn editor_element(entity: Entity<EditorView>, ctx: EditorCtx, window: &mut Window, cx: &mut App) -> AnyElement {
    if entity.read(cx).refocus_text {
        let fh = entity.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        entity.update(cx, |v, _| v.refocus_text = false);
    }
    let view = entity.read(cx);
    let focus_handle = view.focus_handle.clone();
    let has_focus = focus_handle.is_focused(window);
    let th = ctx.theme.clone();
    let find_open = view.doc.find.is_some();
    let link_hover = view.hover_is_link();
    let find_focus_pending = view.doc.find.as_ref().is_some_and(|f| f.focus_query);
    let (q_input, r_input) = (view.find_query_input.clone(), view.find_replace_input.clone());

    let mut d = div()
        .relative()
        .flex_grow(1.)
        .flex_shrink(1.)
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .key_context("SlateEditor")
        .track_focus(&focus_handle)
        .cursor(if link_hover { CursorStyle::PointingHand } else { CursorStyle::IBeam })
        .child(EditorElement { view: entity.clone(), ctx: ctx.clone() });

    // We register actions explicitly below for type clarity.
    {
        let e = entity.clone();
        d = d.on_action(move |_: &EdLeft, _w, cx| { let _ = e.update(cx, |v, cx| v.act_left(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectLeft, _w, cx| { let _ = e.update(cx, |v, cx| v.act_left(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdRight, _w, cx| { let _ = e.update(cx, |v, cx| v.act_right(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectRight, _w, cx| { let _ = e.update(cx, |v, cx| v.act_right(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdWordLeft, _w, cx| { let _ = e.update(cx, |v, cx| v.act_word_left(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectWordLeft, _w, cx| { let _ = e.update(cx, |v, cx| v.act_word_left(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdWordRight, _w, cx| { let _ = e.update(cx, |v, cx| v.act_word_right(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectWordRight, _w, cx| { let _ = e.update(cx, |v, cx| v.act_word_right(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdUp, _w, cx| { let _ = e.update(cx, |v, cx| v.act_up(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectUp, _w, cx| { let _ = e.update(cx, |v, cx| v.act_up(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdDown, _w, cx| { let _ = e.update(cx, |v, cx| v.act_down(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectDown, _w, cx| { let _ = e.update(cx, |v, cx| v.act_down(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdPageUp, _w, cx| { let _ = e.update(cx, |v, cx| v.act_page(false, false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectPageUp, _w, cx| { let _ = e.update(cx, |v, cx| v.act_page(false, true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdPageDown, _w, cx| { let _ = e.update(cx, |v, cx| v.act_page(true, false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectPageDown, _w, cx| { let _ = e.update(cx, |v, cx| v.act_page(true, true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdHome, _w, cx| { let _ = e.update(cx, |v, cx| v.act_home(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectHome, _w, cx| { let _ = e.update(cx, |v, cx| v.act_home(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdEnd, _w, cx| { let _ = e.update(cx, |v, cx| v.act_end(false, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectEnd, _w, cx| { let _ = e.update(cx, |v, cx| v.act_end(true, cx)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdDocHome, _w, cx| { let _ = e.update(cx, |v, cx| { v.doc.set_cursor(0, false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectDocHome, _w, cx| { let _ = e.update(cx, |v, cx| { v.doc.set_cursor(0, true); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdDocEnd, _w, cx| { let _ = e.update(cx, |v, cx| { let n = v.doc.rope.len_chars(); v.doc.set_cursor(n, false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectDocEnd, _w, cx| { let _ = e.update(cx, |v, cx| { let n = v.doc.rope.len_chars(); v.doc.set_cursor(n, true); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdBackspace, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.backspace(false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdWordBackspace, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.backspace(true); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdLineBackspace, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { let (l, _) = v.doc.line_col(); let start = v.doc.rope.line_to_char(l); if v.doc.selection().is_none() && v.doc.cursor > start { v.doc.anchor = Some(start); } v.doc.backspace(false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdDelete, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.delete_forward(false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdWordDelete, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.delete_forward(true); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdEnter, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.newline(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdInsertLineBelow, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.end(false); v.doc.newline(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdInsertLineAbove, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { let (l, _) = v.doc.line_col(); let ind: String = v.doc.line_string(l).chars().take_while(|c| c.is_whitespace()).collect(); let start = v.doc.rope.line_to_char(l); v.doc.set_cursor(start, false); v.doc.insert(&format!("{ind}\n")); v.doc.set_cursor(start + ind.chars().count(), false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdTab, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.indent(false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdShiftTab, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.indent(true); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdToggleComment, _w, cx| { let e2 = e.clone(); let _ = e.update(cx, |v, cx| if !v.doc.read_only { let p = line_comment(&v.doc.path.clone()); v.doc.toggle_comment(p); v.changed(cx); let _ = e2; }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdDeleteLine, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.delete_line(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdDuplicateLine, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.duplicate_line(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdIndentLines, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.indent_lines(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdOutdent, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.indent(true); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectLine, _w, cx| { let _ = e.update(cx, |v, cx| { v.doc.select_line(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdSelectAll, _w, cx| { let _ = e.update(cx, |v, cx| { let n = v.doc.rope.len_chars(); v.doc.select(0, n); v.doc.reveal = None; v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdUndo, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.undo(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdRedo, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.redo(); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdMoveLineUp, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.move_lines(true); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdMoveLineDown, _w, cx| { let _ = e.update(cx, |v, cx| if !v.doc.read_only { v.doc.move_lines(false); v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdEscape, _w, cx| { let _ = e.update(cx, |v, cx| { if v.doc.find.is_some() { v.doc.find = None; } else { v.doc.anchor = None; } v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdNextOccurrence, _w, cx| { let _ = e.update(cx, |v, cx| { match v.doc.selected_text() { None => { if let Some((a, b)) = v.doc.word_at(v.doc.cursor) { v.doc.select(a, b); } } Some(t) => { let hits = find_all(&v.doc.rope, &t, true, 100_000); if let Some((_, b)) = v.doc.selection() { if let Some(&(na, nb)) = hits.iter().find(|h| h.0 >= b).or(hits.first()) { v.doc.select(na, nb); v.doc.reveal = Some(Reveal::Center); } } } } v.changed(cx); }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdGotoDef, _w, cx| { let _ = e.update(cx, |v, cx| { if let Some(w) = v.doc.word_string_at(v.doc.cursor) { cx.emit(EditorEvent::GotoDefinition(w)); } }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdFindRefs, _w, cx| { let _ = e.update(cx, |v, cx| { if let Some(w) = v.doc.word_string_at(v.doc.cursor) { cx.emit(EditorEvent::FindRefs(w)); } }); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdCopy, _w, cx| { let _ = e.update(cx, |v, cx| v.copy_selection(cx, false)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdCut, _w, cx| { let _ = e.update(cx, |v, cx| v.copy_selection(cx, true)); });
        let e = entity.clone();
        d = d.on_action(move |_: &EdPaste, _w, cx| { let _ = e.update(cx, |v, cx| { if v.doc.read_only { return; } if let Some(item) = cx.read_from_clipboard().and_then(|i| i.text()) { v.doc.insert(&item.replace("\r\n", "\n")); v.doc.seal(); v.changed(cx); } }); });
    }

    {
        let e = entity.clone();
        d = d.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_down(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            let _ = e.update(cx, |v, cx| v.on_right_mouse_down(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_move(move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_move(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_up(MouseButton::Left, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_up(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_up_out(MouseButton::Left, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_up(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_exit(move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_exit(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_modifiers_changed(move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_modifiers_changed(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_scroll(move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_scroll_wheel(ev, window, cx));
        });
    }

    if find_open && let (Some(q), Some(r)) = (&q_input, &r_input) {
        let rep_text = r.read(cx).content.to_string();
        let _ = entity.update(cx, |v, _| {
            if let Some(f) = v.doc.find.as_mut()
                && f.replace != rep_text
            {
                f.replace = rep_text;
            }
        });
        d = d.child(find_bar(entity.clone(), q.clone(), r.clone(), &th, window, cx));
        if find_focus_pending {
            let fh = q.focus_handle(cx);
            window.focus(&fh, cx);
            let _ = entity.update(cx, |v, _| {
                if let Some(f) = v.doc.find.as_mut() {
                    f.focus_query = false;
                }
            });
        }
    }
    let _ = has_focus;
    d.into_any_element()
}

fn find_bar(entity: Entity<EditorView>, q: Entity<TextInput>, r: Entity<TextInput>, th: &Theme, _window: &mut Window, cx: &mut App) -> AnyElement {
    let v = entity.read(cx);
    let Some(f) = &v.doc.find else { return div().into_any_element() };
    let show_replace = f.show_replace;
    let case = f.case;
    let n = f.matches.len();
    let label = if f.query.is_empty() || n == 0 {
        "No results".to_string()
    } else {
        format!("{} of {}{}", (f.current + 1).min(n), n, if n >= 20_000 { "+" } else { "" })
    };
    let label_col = if n == 0 && !f.query.is_empty() { th.red } else { th.dim };

    let tog_icon = if show_replace { crate::icons::CHEVRON_DOWN } else { crate::icons::CHEVRON_RIGHT };
    let e1 = entity.clone();
    let toggle_replace = div()
        .id("find-toggle-replace")
        .child(crate::icons::icon_el(tog_icon, 14.0, th.dim))
        .on_click(move |_, _, cx| {
            let _ = e1.update(cx, |v, cx| {
                if let Some(f) = v.doc.find.as_mut() {
                    f.show_replace = !f.show_replace;
                }
                cx.notify();
            });
        });
    let e2 = entity.clone();
    let case_btn = div()
        .id("find-case")
        .w(px(22.))
        .h(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .border_color(if case { th.accent } else { th.border })
        .bg(if case { mul_alpha(th.accent, 0.25) } else { th.input })
        .child(crate::icons::icon_el(crate::icons::CASE_SENSITIVE, 15.0, if case { th.text } else { th.dim }))
        .on_click(move |_, _, cx| {
            let _ = e2.update(cx, |v, cx| {
                if let Some(f) = v.doc.find.as_mut() {
                    f.case = !f.case;
                    f.key.0 = u64::MAX;
                }
                cx.notify();
            });
        });
    let prev = {
        let e = entity.clone();
        div().id("find-prev").child(crate::icons::icon_el(crate::icons::ARROW_UP, 14.0, th.dim)).on_click(move |_, _, cx| {
            let _ = e.update(cx, |v, cx| v.find_step(-1, cx));
        })
    };
    let next = {
        let e = entity.clone();
        div().id("find-next").child(crate::icons::icon_el(crate::icons::ARROW_DOWN, 14.0, th.dim)).on_click(move |_, _, cx| {
            let _ = e.update(cx, |v, cx| v.find_step(1, cx));
        })
    };
    let close = {
        let e = entity.clone();
        div().id("find-close").child(crate::icons::icon_el(crate::icons::CLOSE, 14.0, th.dim)).on_click(move |_, _, cx| {
            let _ = e.update(cx, |v, cx| v.close_find(cx));
        })
    };

    // Its own key context: the editor's bindings are off in here (see
    // `keymap`), so keys typed in the find bar never edit the document.
    let switch_field = {
        let (q, r) = (q.clone(), r.clone());
        move |window: &mut Window, cx: &mut App| {
            let to = if q.focus_handle(cx).is_focused(window) { &r } else { &q };
            if show_replace {
                window.focus(&to.focus_handle(cx), cx);
            }
        }
    };
    let switch_back = switch_field.clone();
    let e_prev = entity.clone();
    let mut bar = div()
        .key_context("FindBar")
        .on_action(move |_: &FindNextField, window, cx| switch_field(window, cx))
        .on_action(move |_: &FindPrevField, window, cx| switch_back(window, cx))
        .on_action(move |_: &FindPrevMatch, _, cx| {
            let _ = e_prev.update(cx, |v, cx| v.find_step(-1, cx));
        })
        .absolute()
        .top(px(0.))
        .right(px(8.))
        .w(px(430.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(6.))
        .rounded(px(6.))
        .bg(th.side)
        .border_1()
        .border_color(th.border)
        .shadow_lg()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(toggle_replace)
                .child(
                    div()
                        .flex_1()
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(th.input)
                        .border_1()
                        .border_color(th.border)
                        .child(q.clone()),
                )
                .child(case_btn)
                .child(div().text_size(px(12.)).text_color(label_col).child(label))
                .child(prev)
                .child(next)
                .child(close),
        );
    if show_replace {
        let rep_one = {
            let e = entity.clone();
            div().id("find-replace-one").child(crate::icons::icon_el(crate::icons::ARROW_RIGHT, 14.0, th.dim)).on_click(move |_, _, cx| {
                let _ = e.update(cx, |v, cx| v.replace_one(cx));
            })
        };
        let rep_all = {
            let e = entity.clone();
            div().id("find-replace-all").child(crate::icons::icon_el(crate::icons::REPLACE_ALL, 14.0, th.dim)).on_click(move |_, _, cx| {
                let _ = e.update(cx, |v, cx| v.replace_all(cx));
            })
        };
        bar = bar.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .pl(px(24.))
                .child(
                    div()
                        .flex_1()
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(th.input)
                        .border_1()
                        .border_color(th.border)
                        .child(r.clone()),
                )
                .child(rep_one)
                .child(rep_all),
        );
    }
    bar.into_any_element()
}

pub fn open_find_on(entity: &Entity<EditorView>, replace: bool, cx: &mut App) {
    let _ = entity.update(cx, |v, cx| v.open_find(replace, cx));
}

// ── minimap (shared with the diff view) ──────────────────────────────────────────

/// Height of one line in the minimap, and the minimap's width.
pub const MM_LINE_H: f32 = 2.0;
pub const MM_W: f32 = 72.0;
const MM_CHAR_W: f32 = 1.15;
const MM_COLS: usize = 60;

/// First line the minimap shows. When the document is taller than the
/// minimap, the minimap scrolls in step with the view, so its top and bottom
/// line up with the document's when the view is at the top or the bottom.
pub fn minimap_first(n_lines: usize, cap: usize, scroll_y: f32, max_y: f32) -> usize {
    let frac = if max_y > 0.0 { (scroll_y / max_y).clamp(0.0, 1.0) } else { 0.0 };
    if n_lines > cap { ((n_lines - cap) as f32 * frac).round() as usize } else { 0 }
}

/// Scroll offset that centres the view on the line `y` px below the top of a
/// minimap that starts at `mm_first`.
pub fn minimap_scroll_for(y: f32, mm_first: usize, view_lines: usize, line_h: f32, max_y: f32) -> f32 {
    let line = mm_first as f32 + y / MM_LINE_H - view_lines as f32 / 2.0;
    (line * line_h).clamp(0.0, max_y)
}

/// How a changed line shows in the minimap: a band across its full width
/// (added or modified lines), or a line along the top of the row below lines
/// that were deleted.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MmBand {
    Row(Col),
    TopEdge(Col),
}

pub fn minimap_band_for(mk: Marker, th: &Theme) -> MmBand {
    match mk {
        Marker::Added => MmBand::Row(mul_alpha(th.git_added, 0.45)),
        Marker::Modified => MmBand::Row(mul_alpha(th.git_modified, 0.45)),
        Marker::DeletedAbove => MmBand::TopEdge(th.git_deleted),
    }
}

/// Quads for a band on minimap row `y` (its top), spanning `r`'s width.
pub fn minimap_band_quad(band: MmBand, r: Bounds<Pixels>, y: f32) -> PaintQuad {
    let (h, c) = match band {
        MmBand::Row(c) => (MM_LINE_H, c),
        MmBand::TopEdge(c) => (1.0, c),
    };
    fill(Bounds::new(point(r.left(), px(y)), size(r.size.width, px(h))), c)
}

/// One line of text in the minimap at row `y`: a small block per word, in
/// its token colour (`fg` where tokens are missing or stale).
pub fn minimap_text(quads: &mut Vec<PaintQuad>, r: Bounds<Pixels>, y: f32, text: &str, toks: Option<&crate::syntax::LineToks>, fg: Col) {
    let mut col = 0usize;
    let draw = |seg: &str, c: Col, col: &mut usize, quads: &mut Vec<PaintQuad>| {
        for word in seg.split_inclusive(char::is_whitespace) {
            let w = word.trim_end();
            let len = w.chars().count();
            if len > 0 && *col < MM_COLS {
                let x = f32::from(r.left()) + 4.0 + *col as f32 * MM_CHAR_W;
                let wpx = (len.min(MM_COLS - *col) as f32 * MM_CHAR_W).max(1.0);
                quads.push(fill(Bounds::new(point(px(x), px(y)), size(px(wpx), px(MM_LINE_H - 0.6))), mul_alpha(c, 0.55)));
            }
            *col += word.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
        }
    };
    match toks {
        Some(t) => {
            let mut b = 0usize;
            for &(len, tok) in t.iter() {
                let e = (b + len as usize).min(text.len());
                if text.is_char_boundary(b) && text.is_char_boundary(e) {
                    draw(&text[b..e], tok.color, &mut col, quads);
                }
                b = e;
            }
            // Tokens can be a frame stale while the line is being edited;
            // never slice the tail from the middle of a UTF-8 character.
            let mut b = b.min(text.len());
            while b < text.len() && !text.is_char_boundary(b) {
                b += 1;
            }
            if b < text.len() {
                draw(&text[b..], fg, &mut col, quads);
            }
        }
        None => draw(text, fg, &mut col, quads),
    }
}

/// The minimap's viewport slider: `view_lines` rows from the view's first line.
pub fn minimap_slider(r: Bounds<Pixels>, first: usize, mm_first: usize, view_lines: usize, th: &Theme) -> PaintQuad {
    let sy = f32::from(r.top()) + first.saturating_sub(mm_first) as f32 * MM_LINE_H;
    let c = if th.dark { alpha(hex(0xffffff), 14) } else { alpha(hex(0x000000), 10) };
    fill(Bounds::new(point(r.left(), px(sy)), size(r.size.width, px(view_lines as f32 * MM_LINE_H))), c)
}

/// Scrollbar overview marks, merged so the quad count is bounded by the
/// scrollbar's height in pixels rather than by the number of marked lines (a
/// new 100k-line file marks every line as added). Lines map to pixel rows as
/// `line / n_lines * height`. Each run covers rows `start..=end` of one kind,
/// and is drawn from `start` to `end + 2` px, like the per-line 2 px marks it replaces.
pub fn scrollbar_mark_runs<K: Copy + Ord>(marks: impl Iterator<Item = (usize, K)>, n_lines: usize, height: f32) -> Vec<(K, u32, u32)> {
    let n = n_lines.max(1) as f32;
    let mut rows: Vec<(K, u32)> = marks.map(|(line, k)| (k, (line as f32 / n * height).floor().max(0.0) as u32)).collect();
    rows.sort_unstable();
    rows.dedup();
    let mut runs: Vec<(K, u32, u32)> = vec![];
    for (k, r) in rows {
        match runs.last_mut() {
            Some((pk, _, end)) if *pk == k && r <= *end + 1 => *end = r,
            _ => runs.push((k, r, r)),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::{Marker, MmBand, char_to_utf16, minimap_band_for, minimap_band_quad, minimap_first, minimap_scroll_for, scrollbar_mark_runs, utf16_to_char, MM_LINE_H};
    use crate::theme::Theme;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn change_markers_span_the_full_width_of_the_minimap() {
        let th = Theme::warm_dark();
        let r = Bounds::new(point(px(900.), px(40.)), size(px(72.), px(800.)));
        for (mk, want_h) in [(Marker::Added, MM_LINE_H), (Marker::Modified, MM_LINE_H), (Marker::DeletedAbove, 1.0)] {
            let q = minimap_band_quad(minimap_band_for(mk, &th), r, 100.0);
            assert_eq!((q.bounds.origin.x, q.bounds.size.width), (r.left(), r.size.width), "{mk:?}");
            assert_eq!((q.bounds.origin.y, q.bounds.size.height), (px(100.), px(want_h)), "{mk:?}");
        }
        assert!(matches!(minimap_band_for(Marker::Added, &th), MmBand::Row(_)));
        assert_ne!(minimap_band_for(Marker::Added, &th), minimap_band_for(Marker::Modified, &th));
    }

    #[test]
    fn minimap_scrolls_with_the_view_and_clicks_centre_the_line() {
        // Shorter than the minimap: it never scrolls.
        assert_eq!(minimap_first(100, 400, 500.0, 1940.0), 0);
        // Taller: top at the top, bottom at the bottom, in step in between.
        let (n, cap, max_y) = (1000, 400, 997.0 * 20.0);
        assert_eq!(minimap_first(n, cap, 0.0, max_y), 0);
        assert_eq!(minimap_first(n, cap, max_y, max_y), n - cap);
        assert_eq!(minimap_first(n, cap, max_y / 2.0, max_y), 300);
        assert_eq!(minimap_first(n, cap, max_y * 2.0, max_y), n - cap, "overscroll clamps");
        // Clicking line 500's row (minimap at 300) centres line 500 in a 40-line view.
        let y = (500 - 300) as f32 * MM_LINE_H;
        assert_eq!(minimap_scroll_for(y, 300, 40, 20.0, max_y), (500.0 - 20.0) * 20.0);
        assert_eq!(minimap_scroll_for(0.0, 0, 40, 20.0, max_y), 0.0, "clamped at the top");
        assert_eq!(minimap_scroll_for(1e6, 600, 40, 20.0, max_y), max_y, "clamped at the bottom");
    }
    use crate::input::{to_utf16_offset, to_utf8_offset};
    use ropey::Rope;

    /// The string-based conversions the IME handler used before (each one
    /// copied the whole document): the oracle for the O(log n) rope versions.
    fn oracle_char_to_utf16(text: &str, ch: usize) -> usize {
        let byte = text.char_indices().nth(ch).map(|(i, _)| i).unwrap_or(text.len());
        to_utf16_offset(text, byte)
    }
    fn oracle_utf16_to_char(text: &str, u: usize) -> usize {
        let byte = to_utf8_offset(text, u).min(text.len());
        text[..byte].chars().count()
    }

    #[test]
    fn ime_offsets_match_string_conversions() {
        // ASCII, 2-, 3- and 4-byte chars (the last is a UTF-16 surrogate pair), CRLF.
        let text = "fn main() {\r\n    let é = \"中文\"; // 😀 ok\n\t👍🏽x\n}\n";
        let rope = Rope::from_str(text);
        let n = text.chars().count();
        for ch in 0..=n {
            let u = oracle_char_to_utf16(text, ch);
            assert_eq!(char_to_utf16(&rope, ch), u, "char {ch} -> utf16");
            assert_eq!(utf16_to_char(&rope, u), ch, "utf16 {u} -> char");
        }
        // Out of range clamps to the end instead of panicking.
        let end16 = oracle_char_to_utf16(text, n);
        assert_eq!(char_to_utf16(&rope, n + 50), end16);
        assert_eq!(utf16_to_char(&rope, end16 + 50), n);
        assert_eq!(oracle_utf16_to_char(text, end16 + 50), n);
        // The text the platform asks for is the rope slice between the converted offsets.
        let (a, b) = (utf16_to_char(&rope, 12), utf16_to_char(&rope, 30));
        let (ba, bb) = (to_utf8_offset(text, 12), to_utf8_offset(text, 30));
        assert_eq!(rope.slice(a..b).to_string(), &text[ba..bb]);
    }

    #[test]
    fn mark_runs_are_bounded_by_height_and_cover_every_mark() {
        // Every line of a 124k-line file marked: one run per kind, not 124k quads.
        let runs = scrollbar_mark_runs((0..124_000).map(|l| (l, 0u8)), 124_000, 900.0);
        assert_eq!(runs, vec![(0, 0, 899)]);

        // Sparse marks of two kinds: each mark's row is covered by a run of its kind.
        let marks: Vec<(usize, u8)> = vec![(10, 0), (11, 0), (12, 1), (500, 0), (999, 1), (5000, 1)];
        let runs = scrollbar_mark_runs(marks.iter().copied(), 10_000, 800.0);
        for &(line, k) in &marks {
            let row = (line as f32 / 10_000.0 * 800.0).floor() as u32;
            assert!(runs.iter().any(|&(rk, a, b)| rk == k && a <= row && row <= b), "mark {line} ({k}) not covered: {runs:?}");
        }
        assert!(runs.len() <= marks.len());
        // Adjacent rows of one kind merge; a gap starts a new run.
        let runs = scrollbar_mark_runs([(0, 0u8), (1, 0), (3, 0)].into_iter(), 100, 100.0);
        assert_eq!(runs, vec![(0, 0, 1), (0, 3, 3)]);

        assert!(scrollbar_mark_runs(std::iter::empty::<(usize, u8)>(), 0, 500.0).is_empty());
    }
}

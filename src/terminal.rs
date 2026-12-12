//! Terminal pane: libghostty-vt does the VT state machine, we own the PTY
//! (see `pty.rs`), input encoding (via the lib's encoders), and drawing.
//!
//! Threading: the PTY reader thread feeds a parser thread that calls
//! `ghostty_terminal_vt_write` under the terminal lock and pings the UI
//! wake task; lib callbacks (title/bell/clipboard) fire on that parser
//! thread and only touch the shared callback state.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    KeyDownEvent, KeyUpEvent, Keystroke, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ScrollEvent, SharedString, ShapedLine, Style, Task,
    TextRun, UTF16Selection, Window, actions, div, fill, font, point, prelude::*, px, quad,
    relative, size,
};

use crate::editor::{MAC, primary};
mod ghostty;
mod pty;

use self::ghostty::{CursorShape, GhosttyTerm, Rgb, Shared};
use self::pty::{PtyChild, PtyEvent, SpawnOpts};
use crate::theme::{Col, Theme, hex, mul_alpha};

actions!(slate_terminal, [TermPaste]);

/// Default 16-colour palette, tuned to the warm UI theme.
fn ansi16(dark: bool) -> [Col; 16] {
    if dark {
        [
            hex(0x3a3a38), hex(0xe5675f), hex(0x8fc49d), hex(0xe2c686), hex(0x8fb4e6), hex(0xcc76d1), hex(0x7fc4c4), hex(0xc0bcb1),
            hex(0x6a6a68), hex(0xf08079), hex(0xa9d6b4), hex(0xf0d79e), hex(0xaac7ec), hex(0xdd9ce4), hex(0x9ad8d8), hex(0xe8e4dd),
        ]
    } else {
        [
            hex(0x2b2a27), hex(0xc4423a), hex(0x3d8a55), hex(0x9a6a00), hex(0x2f6fb5), hex(0x8f4fa0), hex(0x1b7c83), hex(0x6f6c65),
            hex(0x8d8a83), hex(0xd9534a), hex(0x4ea366), hex(0xb58300), hex(0x3f84cf), hex(0xa84fa0), hex(0x2a9aa1), hex(0xa29f98),
        ]
    }
}

fn rgb(c: Rgb) -> Col {
    hex(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32)
}

/// Normalize pasted text for the PTY: CRLF/LF become CR, tabs kept, all
/// other control characters (including ESC) dropped so a paste can never
/// inject keystrokes/escape sequences into the shell or a TUI.
fn sanitize_paste(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\r');
            }
            '\n' => out.push('\r'),
            '\t' => out.push('\t'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub struct TermPane {
    term: Arc<Mutex<GhosttyTerm>>,
    shared: Arc<Shared>,
    pty: Option<PtyChild>,
    writer_tx: Option<flume::Sender<Vec<u8>>>,
    wake_tx: Option<flume::Sender<()>>,
    wake_rx: Option<flume::Receiver<()>>,
    pending_cwd: Option<PathBuf>,
    pub title: String,
    pub cwd: Option<PathBuf>,
    pub exited: bool,
    pub start_error: Option<String>,
    pub bell_unseen: bool,
    pub last_activity: Option<Instant>,
    pub size: (usize, usize),
    cell: (f32, f32),
    selecting: bool,
}

impl TermPane {
    /// Create the (not yet spawned) pane. The PTY starts lazily at the
    /// first layout (`ensure_started`) so the shell never sees a
    /// placeholder 80x24 winsize.
    pub fn spawn(cwd: &Path) -> Result<TermPane, String> {
        let shared = Shared::new();
        let term = GhosttyTerm::new(80, 24, &shared)?;
        // Created here (not in ensure_started) so TermView::new can take
        // the receiver and start its wake task immediately.
        let (wake_tx, wake_rx) = flume::unbounded::<()>();
        Ok(TermPane {
            term: Arc::new(Mutex::new(term)),
            shared,
            pty: None,
            writer_tx: None,
            wake_tx: Some(wake_tx),
            wake_rx: Some(wake_rx),
            pending_cwd: Some(cwd.to_path_buf()),
            title: "Terminal".into(),
            cwd: None,
            exited: false,
            start_error: None,
            bell_unseen: false,
            last_activity: None,
            size: (80, 24),
            cell: (8.0, 16.0),
            selecting: false,
        })
    }

    fn ensure_started(&mut self) {
        let Some(cwd) = self.pending_cwd.take() else { return };
        let mut env = std::collections::HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "slate".to_string());
        env.insert("TERM_PROGRAM_VERSION".to_string(), env!("CARGO_PKG_VERSION").to_string());
        let shell_path = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".to_string());
        // A login shell, so GUI-launched apps on macOS still get the user's PATH.
        let opts = SpawnOpts {
            program: shell_path,
            args: vec!["-l".to_string()],
            cwd,
            env,
            cols: self.size.0.min(u16::MAX as usize) as u16,
            rows: self.size.1.min(u16::MAX as usize) as u16,
        };
        match PtyChild::spawn(opts) {
            Ok((child, events)) => {
                let writer_tx = child.writer_sender();
                self.shared.set_writer(writer_tx.clone());
                self.writer_tx = Some(writer_tx);
                self.pty = Some(child);
                let wake_tx = self.wake_tx.clone().expect("wake channel created at spawn");
                let term = self.term.clone();
                let shared = self.shared.clone();
                std::thread::spawn(move || {
                    for ev in events.iter() {
                        match ev {
                            PtyEvent::Data(bytes) => {
                                term.lock().unwrap().vt_write(&bytes);
                                let _ = wake_tx.send(());
                            }
                            PtyEvent::Exited(_) => {
                                shared.set_exited();
                                let _ = wake_tx.send(());
                            }
                        }
                    }
                });
                self.term.lock().unwrap().resize(
                    self.size.0.min(u16::MAX as usize) as u16,
                    self.size.1.min(u16::MAX as usize) as u16,
                    self.cell.0.max(1.0) as u32,
                    self.cell.1.max(1.0) as u32,
                );
            }
            Err(e) => {
                self.start_error = Some(format!("couldn't start shell: {e}"));
                self.exited = true;
            }
        }
    }

    fn write(&self, bytes: Vec<u8>) {
        if let Some(tx) = &self.writer_tx {
            let _ = tx.send(bytes);
        }
    }

    /// Drain shared callback state into the pane (UI thread only).
    fn drain_shared(&mut self, cx: &mut App) {
        let (title, pwd, bell, clip_writes) = self.shared.drain();
        if let Some(t) = title {
            self.title = if t.is_empty() { "Terminal".into() } else { t };
        }
        if let Some(p) = pwd {
            self.cwd = Some(p);
        }
        if bell {
            self.bell_unseen = true;
        }
        if self.shared.take_exited() {
            self.exited = true;
        }
        for text in clip_writes {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        self.last_activity = Some(Instant::now());
    }

    fn window_size_px(&self) -> (u32, u32, u32, u32) {
        (
            (self.size.0 as f32 * self.cell.0) as u32,
            (self.size.1 as f32 * self.cell.1) as u32,
            self.cell.0.max(1.0) as u32,
            self.cell.1.max(1.0) as u32,
        )
    }

    fn resize(&mut self, cols: usize, lines: usize, cell: (f32, f32)) {
        let (cols, lines) = (cols.max(2), lines.max(1));
        let size_changed = (cols, lines) != self.size;
        let cell_changed = cell != self.cell;
        if !size_changed && !cell_changed {
            return;
        }
        self.size = (cols, lines);
        self.cell = cell;
        let (pw, ph, cw, ch) = self.window_size_px();
        // Resize the grid first so output produced in response to the PTY
        // SIGWINCH is parsed at the new size, not the old one.
        self.term.lock().unwrap().resize(cols.min(u16::MAX as usize) as u16, lines.min(u16::MAX as usize) as u16, cw, ch);
        let mut t = self.term.lock().unwrap();
        t.set_mouse_size(pw, ph, cw, ch);
        drop(t);
        if let Some(pty) = &self.pty {
            pty.resize(cols.min(u16::MAX as usize) as u16, lines.min(u16::MAX as usize) as u16);
        }
    }

    pub fn shutdown(&self) {
        if let Some(pty) = &self.pty {
            pty.shutdown();
        }
    }

    fn paste(&self, text: &str) {
        let bracketed = self.term.lock().unwrap().bracketed_paste();
        let s = sanitize_paste(text);
        let encoded = GhosttyTerm::paste_encode(bracketed, s.as_bytes());
        self.write(encoded);
    }

    fn copy_selection(&self, cx: &mut App) -> bool {
        match self.term.lock().unwrap().selection_to_string() {
            Some(t) if !t.is_empty() => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
                true
            }
            _ => false,
        }
    }
}

impl Drop for TermPane {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ── view entity ────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelKind {
    Simple,
    Block,
}

pub struct TermView {
    pub pane: TermPane,
    pub focus_handle: FocusHandle,
    last_bounds: Option<Bounds<Pixels>>,
    last_inner: Option<Point<Pixels>>,
    last_cw: f32,
    last_ch: f32,
    last_cursor_rect: Option<Bounds<Pixels>>,
    _wake_task: Task<()>,
    _blink_task: Task<()>,
    bell_task: Task<()>,
    /// Button currently held down and reported to the app (mouse modes).
    mouse_button: Option<(MouseButton, u32)>,
    /// Fractional cell accumulator for trackpad (pixel) wheel deltas.
    scroll_accum: f32,
    hover_link: Option<String>,
    hover_cell: Option<(usize, usize)>,
    /// IME marked (composing) text, not yet sent to the PTY.
    marked: String,
    /// Keys currently held, for kitty repeat/release encoding.
    pressed: HashSet<String>,
    blink_on: bool,
    blinking: bool,
    was_focused: bool,
    focus_sent: bool,
    bell_at: Option<Instant>,
    term_dirty: bool,
    find_open: bool,
    find_query: String,
    scrollbar_dragging: bool,
    /// Per-pane font zoom (Cmd+= / Cmd+- / Cmd+0 while focused).
    font_scale: f32,
    copy_on_select: bool,
    menu: Option<Point<Pixels>>,
    menu_hover: Option<usize>,
    // Selection state in SCREEN coordinates (absolute row, col).
    sel_anchor: Option<(u16, u32)>,
    sel_cursor: Option<(u16, u32)>,
    sel_kind: SelKind,
    // Vi copy-mode.
    vi_mode: bool,
    vi_cursor: Option<(u32, u16)>, // (screen row, col)
    vi_anchor: Option<(u32, u16)>,
    vi_anchor_lines: bool,
    vi_pending_g: bool,
    last_clipboard_refresh: Option<Instant>,
    /// Last frame cursor in viewport coords + scrollbar offset, for vi entry.
    last_cursor_abs: Option<(u32, u16)>,
    last_scroll_offset: u64,
    /// Kitty graphics texture cache: (image_id, generation) -> image.
    image_cache: HashMap<(u32, u64), Arc<gpui::RenderImage>>,
}

impl TermView {
    pub fn new(mut pane: TermPane, cx: &mut Context<Self>) -> Self {
        let wake_rx = pane.wake_rx.take();
        let mut view = TermView {
            pane,
            focus_handle: cx.focus_handle(),
            last_bounds: None,
            last_inner: None,
            last_cw: 8.0,
            last_ch: 16.0,
            last_cursor_rect: None,
            _wake_task: Task::ready(()),
            _blink_task: Task::ready(()),
            bell_task: Task::ready(()),
            mouse_button: None,
            scroll_accum: 0.0,
            hover_link: None,
            hover_cell: None,
            marked: String::new(),
            pressed: HashSet::new(),
            blink_on: true,
            blinking: false,
            was_focused: false,
            focus_sent: false,
            bell_at: None,
            term_dirty: false,
            find_open: false,
            find_query: String::new(),
            scrollbar_dragging: false,
            font_scale: 1.0,
            copy_on_select: false,
            menu: None,
            menu_hover: None,
            sel_anchor: None,
            sel_cursor: None,
            sel_kind: SelKind::Simple,
            vi_mode: false,
            vi_cursor: None,
            vi_anchor: None,
            vi_anchor_lines: false,
            vi_pending_g: false,
            last_clipboard_refresh: None,
            last_cursor_abs: None,
            last_scroll_offset: 0,
            image_cache: HashMap::new(),
        };
        if let Some(rx) = wake_rx {
            // The parser thread pings after every vt_write batch; drain
            // shared callback state and repaint. Batching pings keeps an
            // output flood from starving painting/input.
            view._wake_task = cx.spawn(async move |this, cx| loop {
                match rx.recv_async().await {
                    Ok(_) => {
                        while rx.try_recv().is_ok() {}
                        let ok = this.update(cx, |v, cx| {
                            v.term_dirty = true;
                            v.pane.drain_shared(cx);
                            // Refresh the clipboard cache the lib's
                            // synchronous read callback answers from
                            // (throttled: at most ~2x/sec, on wakeups).
                            let due = v.last_clipboard_refresh.is_none_or(|t| t.elapsed() > Duration::from_millis(500));
                            if due {
                                v.last_clipboard_refresh = Some(Instant::now());
                                if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                                    v.pane.shared.set_clipboard_cache(text);
                                }
                            }
                            if v.pane.bell_unseen && v.bell_at.is_none() {
                                v.bell_at = Some(Instant::now());
                                v.bell_task = cx.spawn(async move |this, cx| {
                                    cx.background_executor().timer(Duration::from_millis(180)).await;
                                    let _ = this.update(cx, |v, cx| {
                                        v.bell_at = None;
                                        cx.notify();
                                    });
                                });
                            }
                            cx.notify();
                        });
                        if ok.is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            });
        }
        view._blink_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(530)).await;
            if this
                .update(cx, |v, cx| {
                    if v.blinking {
                        v.blink_on = !v.blink_on;
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        });
        view
    }

    fn marked_utf16_len(&self) -> usize {
        crate::input::to_utf16_offset(&self.marked, self.marked.len())
    }

    fn send_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.pane.write(text.to_string().into_bytes());
        self.clear_selection();
        cx.notify();
    }

    // ── geometry helpers ───────────────────────────────────────────────────

    fn screen_cell(&self, p: Point<Pixels>) -> (usize, usize) {
        let inner = self.last_inner.unwrap_or(self.last_bounds.map(|b| b.origin).unwrap_or(point(px(0.), px(0.))));
        let cw = self.last_cw.max(1.0);
        let ch = self.last_ch.max(1.0);
        let col = ((f32::from(p.x - inner.x)) / cw).floor().max(0.0) as usize;
        let line = ((f32::from(p.y - inner.y)) / ch).floor().max(0.0) as usize;
        (col.min(self.pane.size.0.saturating_sub(1)), line.min(self.pane.size.1.saturating_sub(1)))
    }

    fn rel_px(&self, p: Point<Pixels>) -> (f32, f32) {
        let inner = self.last_inner.unwrap_or(self.last_bounds.map(|b| b.origin).unwrap_or(point(px(0.), px(0.))));
        ((f32::from(p.x - inner.x)).max(0.0), (f32::from(p.y - inner.y)).max(0.0))
    }

    fn hyperlink_at(&self, col: usize, vrow: usize) -> Option<String> {
        let term = self.pane.term.lock().unwrap();
        if let Some(uri) = term.hyperlink_uri_at(col as u16, vrow as u16) {
            return Some(uri);
        }
        // Auto-detect plain-text URLs on the line.
        let (_, offset, _) = term.scrollbar();
        let text = term.line_text_screen(offset as u32 + vrow as u32, self.pane.size.0.min(u16::MAX as usize) as u16);
        plain_url_at(&text, col)
    }

    // ── selection ──────────────────────────────────────────────────────────

    fn apply_selection(&mut self) {
        let mut t = self.pane.term.lock().unwrap();
        match (self.sel_anchor, self.sel_cursor) {
            (Some(a), Some(c)) => t.set_selection(Some((a, c, self.sel_kind == SelKind::Block))),
            _ => t.clear_selection(),
        }
    }

    fn clear_selection(&mut self) {
        self.sel_anchor = None;
        self.sel_cursor = None;
        self.pane.term.lock().unwrap().clear_selection();
    }

    fn abs_point(&self, col: usize, vrow: usize) -> (u16, u32) {
        let offset = self.pane.term.lock().unwrap().scrollbar().1;
        (col as u16, offset as u32 + vrow as u32)
    }

    // ── mouse ──────────────────────────────────────────────────────────────

    fn mouse_mod_bits(m: &gpui::Modifiers) -> u32 {
        (m.shift as u32) * 1 + (m.alt as u32) * 4 + (m.control as u32) * 2
    }

    fn encode_mouse_lib(&mut self, action: u32, button: MouseButton, pos: Point<Pixels>, m: &gpui::Modifiers) -> Option<Vec<u8>> {
        let btn = match button {
            MouseButton::Left => 1,
            MouseButton::Right => 2,
            MouseButton::Middle => 3,
            _ => return None,
        };
        self.encode_mouse_raw(action, btn, pos, m)
    }

    fn encode_mouse_raw(&mut self, action: u32, button: u32, pos: Point<Pixels>, m: &gpui::Modifiers) -> Option<Vec<u8>> {
        let (x, y) = self.rel_px(pos);
        self.pane.term.lock().unwrap().encode_mouse(action, button, Self::mouse_mod_bits(m), x, y)
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        if self.menu.is_some() {
            let hit = self.menu_hit(ev.position);
            self.menu = None;
            self.menu_hover = None;
            if let Some(idx) = hit {
                self.menu_action(idx, cx);
            }
            cx.notify();
            return;
        }
        if self.in_scrollbar(ev.position) {
            self.scrollbar_dragging = true;
            self.scroll_to_y(ev.position.y, cx);
            return;
        }
        let (col, line) = self.screen_cell(ev.position);
        // Cmd/Ctrl-click opens a hyperlink under the cursor.
        if ev.modifiers.platform {
            if let Some(uri) = self.hyperlink_at(col, line) {
                cx.open_url(&uri);
                cx.notify();
                return;
            }
        }
        let tracking = self.pane.term.lock().unwrap().mouse_tracking();
        // Mouse reporting: forward to the app unless Shift forces a local
        // selection (the usual terminal convention).
        if tracking != 0 && !ev.modifiers.shift {
            if let Some(bytes) = self.encode_mouse_lib(0, ev.button, ev.position, &ev.modifiers) {
                let btn = match ev.button {
                    MouseButton::Left => 1,
                    MouseButton::Right => 2,
                    MouseButton::Middle => 3,
                    _ => 0,
                };
                self.mouse_button = Some((ev.button, btn));
                self.pane.selecting = false;
                self.pane.write(bytes);
                cx.notify();
            }
            return;
        }
        if ev.button == MouseButton::Middle {
            if let Some(item) = cx.read_from_clipboard().and_then(|i| i.text()) {
                self.pane.paste(&item);
                cx.notify();
            }
            return;
        }
        if ev.button == MouseButton::Right {
            // Context menu (mouse-reporting apps already returned above).
            let (bl, bt, br, bb) = self
                .last_bounds
                .map(|b| (f32::from(b.left()), f32::from(b.top()), f32::from(b.right()), f32::from(b.bottom())))
                .unwrap_or((0.0, 0.0, f32::from(ev.position.x) + Self::MENU_W, f32::from(ev.position.y) + 200.0));
            let h = 4.0 + Self::MENU_ITEMS.len() as f32 * Self::MENU_ITEM_H + 4.0;
            let x = f32::from(ev.position.x).min(br - Self::MENU_W - 4.0).max(bl + 4.0);
            let y = f32::from(ev.position.y).min(bb - h - 4.0).max(bt + 4.0);
            self.menu = Some(point(px(x), px(y)));
            self.menu_hover = None;
            cx.notify();
            return;
        }
        if ev.button != MouseButton::Left {
            return;
        }
        let pt = self.abs_point(col, line);
        if ev.modifiers.shift && self.sel_anchor.is_some() {
            self.sel_cursor = Some(pt);
            self.pane.selecting = true;
            self.apply_selection();
            cx.notify();
            return;
        }
        if ev.modifiers.alt {
            self.sel_kind = SelKind::Block;
            self.sel_anchor = Some(pt);
            self.sel_cursor = Some(pt);
            self.pane.selecting = true;
            self.apply_selection();
            cx.notify();
            return;
        }
        self.sel_kind = SelKind::Simple;
        if ev.click_count >= 3 {
            // Lines: whole row(s) of the clicked line.
            self.sel_anchor = Some((0, pt.1));
            self.sel_cursor = Some((self.pane.size.0.saturating_sub(1) as u16, pt.1));
        } else if ev.click_count == 2 {
            let (a, b) = self.expand_word(pt);
            self.sel_anchor = Some(a);
            self.sel_cursor = Some(b);
        } else {
            self.sel_anchor = Some(pt);
            self.sel_cursor = Some(pt);
        }
        self.pane.selecting = true;
        self.apply_selection();
        cx.notify();
    }

    fn expand_word(&self, pt: (u16, u32)) -> ((u16, u32), (u16, u32)) {
        let cols = self.pane.size.0.min(u16::MAX as usize) as u16;
        let text: Vec<char> = self.pane.term.lock().unwrap().line_text_screen(pt.1, cols).chars().collect();
        let col = pt.0 as usize;
        if col >= text.len() || text.is_empty() {
            return (pt, pt);
        }
        fn class(c: char) -> u8 {
            if c.is_whitespace() {
                0
            } else if ",│`|:\"'()[]{}<>".contains(c) {
                1
            } else {
                2
            }
        }
        let k = class(text[col]);
        let mut a = col;
        while a > 0 && class(text[a - 1]) == k {
            a -= 1;
        }
        let mut b = col;
        while b + 1 < text.len() && class(text[b + 1]) == k {
            b += 1;
        }
        ((a as u16, pt.1), (b as u16, pt.1))
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            let hit = self.menu_hit(ev.position);
            if hit != self.menu_hover {
                self.menu_hover = hit;
                cx.notify();
            }
            return;
        }
        if self.scrollbar_dragging {
            self.scroll_to_y(ev.position.y, cx);
            return;
        }
        let (col, line) = self.screen_cell(ev.position);
        let link = self.hyperlink_at(col, line);
        let link_changed = self.hover_link != link;
        self.hover_link = link;
        self.hover_cell = Some((col, line));
        if self.pane.selecting {
            self.sel_cursor = Some(self.abs_point(col, line));
            self.apply_selection();
            cx.notify();
            return;
        }
        // Mouse motion reporting (the encoder decides per tracking mode;
        // an empty result means the mode doesn't report this motion).
        let btn = match ev.pressed_button {
            Some(b) => match b {
                MouseButton::Left => 1,
                MouseButton::Right => 2,
                MouseButton::Middle => 3,
                _ => 0,
            },
            None => 0,
        };
        if ev.pressed_button.is_some() || self.pane.term.lock().unwrap().mouse_tracking() == 4 {
            if let Some(bytes) = self.encode_mouse_raw(2, btn, ev.position, &ev.modifiers) {
                self.pane.write(bytes);
                cx.notify();
                return;
            }
        }
        if link_changed {
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.scrollbar_dragging {
            self.scrollbar_dragging = false;
            return;
        }
        if let Some((btn, _)) = self.mouse_button.take_if(|(b, _)| *b == ev.button) {
            if let Some(bytes) = self.encode_mouse_lib(1, btn, ev.position, &ev.modifiers) {
                self.pane.write(bytes);
            }
            cx.notify();
            return;
        }
        let was_selecting = self.pane.selecting;
        self.pane.selecting = false;
        if was_selecting && self.copy_on_select {
            self.pane.copy_selection(cx);
        }
    }

    fn on_scroll_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(self.last_ch));
        let mut dy = f32::from(d.y);
        if ev.modifiers.shift && f32::from(d.x) != 0.0 {
            dy = f32::from(d.x);
        }
        // Accumulate fractional cells so trackpad pixel deltas aren't lost.
        self.scroll_accum += dy / self.last_ch.max(1.0);
        let n = self.scroll_accum.trunc() as i32;
        if n == 0 {
            return;
        }
        self.scroll_accum -= n as f32;
        // GPUI: positive delta = wheel down (toward newer output)
        let tracking = self.pane.term.lock().unwrap().mouse_tracking();
        if tracking != 0 {
            // SAFETY of mapping: ghostty mouse buttons FOUR/FIVE are wheel up/down.
            let btn: u32 = if n > 0 { 5 } else { 4 };
            let mut sent = false;
            for _ in 0..n.unsigned_abs().min(20) {
                if let Some(bytes) = self.encode_mouse_raw(0, btn, ev.position, &ev.modifiers) {
                    self.pane.write(bytes);
                    sent = true;
                }
            }
            if sent {
                cx.notify();
                return;
            }
        }
        let alt = self.pane.term.lock().unwrap().alt_screen();
        let alt_scroll = alt && self.pane.term.lock().unwrap().mode_enabled(1007, false);
        if alt_scroll {
            let seq: &[u8] = if n > 0 { b"\x1bOB" } else { b"\x1bOA" };
            let mut bytes = vec![];
            for _ in 0..n.unsigned_abs().min(20) {
                bytes.extend_from_slice(seq);
            }
            self.pane.write(bytes);
        } else {
            // ghostty delta: up is negative; wheel down (n>0) moves viewport down.
            self.pane.term.lock().unwrap().scroll_delta(n as i64);
        }
        cx.notify();
    }

    // ── scrollbar & menu ───────────────────────────────────────────────────

    fn scroll_to_y(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(inner) = self.last_inner else { return };
        let track_h = self.pane.size.1 as f32 * self.last_ch;
        if track_h <= 0.0 {
            return;
        }
        let mut t = self.pane.term.lock().unwrap();
        let (total, _off, len) = t.scrollbar();
        if total <= len {
            return;
        }
        let frac = ((f32::from(y - inner.y)) / track_h).clamp(0.0, 1.0);
        let row = (frac * total as f32 - len as f32 / 2.0).round().clamp(0.0, (total - len) as f32) as u64;
        t.scroll_row(row);
        cx.notify();
    }

    fn in_scrollbar(&self, p: Point<Pixels>) -> bool {
        self.last_bounds
            .map(|b| p.x >= b.right() - px(10.0) && p.y >= b.top() && p.y <= b.bottom())
            .unwrap_or(false)
    }

    const MENU_ITEMS: [&'static str; 5] = ["Copy", "Paste", "Select All", "Clear Screen", "Find…"];
    const MENU_W: f32 = 178.0;
    const MENU_ITEM_H: f32 = 24.0;

    fn menu_hit(&self, p: Point<Pixels>) -> Option<usize> {
        let o = self.menu?;
        if f32::from(p.x) < f32::from(o.x) || f32::from(p.x) > f32::from(o.x) + Self::MENU_W {
            return None;
        }
        for i in 0..Self::MENU_ITEMS.len() {
            let y0 = f32::from(o.y) + 4.0 + i as f32 * Self::MENU_ITEM_H;
            if f32::from(p.y) >= y0 && f32::from(p.y) < y0 + Self::MENU_ITEM_H {
                return Some(i);
            }
        }
        None
    }

    fn menu_action(&mut self, idx: usize, cx: &mut Context<Self>) {
        match idx {
            0 => {
                self.pane.copy_selection(cx);
            }
            1 => {
                if let Some(item) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    self.pane.paste(&item);
                }
            }
            2 => {
                let total = self.pane.term.lock().unwrap().total_rows();
                let last_row = total.saturating_sub(1) as u32;
                let last_col = self.pane.size.0.saturating_sub(1) as u16;
                self.sel_anchor = Some((0, 0));
                self.sel_cursor = Some((last_col, last_row));
                self.sel_kind = SelKind::Simple;
                self.apply_selection();
            }
            3 => {
                self.pane.write(b"\x0c".to_vec());
            }
            4 => {
                self.find_open = true;
            }
            _ => {}
        }
        cx.notify();
    }

    // ── find (ghostty search) ──────────────────────────────────────────────

    fn find_apply_needle(&mut self) {
        let q = self.find_query.clone();
        self.pane.term.lock().unwrap().search_set_needle(q.as_bytes());
    }

    /// Cmd+Up/Down: jump the viewport to the previous/next shell prompt
    /// (OSC 133 semantic marks).
    fn jump_prompt(&mut self, dir: i32) {
        let cols = self.pane.size.0.min(u16::MAX as usize) as u16;
        let mut t = self.pane.term.lock().unwrap();
        let (total, offset, len) = t.scrollbar();
        if total == 0 {
            return;
        }
        let cur = self
            .last_cursor_abs
            .map(|(r, _)| r as i64)
            .unwrap_or((offset + len.saturating_sub(1)) as i64);
        let mut row = cur + dir as i64;
        while row >= 0 && (row as u64) < total {
            let r = row as u32;
            let is_prompt = (0..cols).any(|c| t.cell_semantic(r, c) == 2);
            if is_prompt {
                let target = (row as u64).saturating_sub(len / 4);
                t.scroll_row(target);
                return;
            }
            row += dir as i64;
        }
    }

    fn find_step(&mut self, delta: i32) {
        let mut t = self.pane.term.lock().unwrap();
        if delta >= 0 {
            t.search_next();
        } else {
            t.search_prev();
        }
        // The lib sets its own selection for the match; drop ours.
        self.sel_anchor = None;
        self.sel_cursor = None;
    }

    // ── vi mode (ours; ghostty lib has no vi cursor) ───────────────────────

    fn vi_enter(&mut self) {
        if self.vi_mode {
            return;
        }
        self.vi_mode = true;
        let cur = self.last_cursor_abs.unwrap_or((self.last_scroll_offset as u32, 0));
        self.vi_cursor = Some(cur);
        self.vi_anchor = None;
        self.vi_anchor_lines = false;
        self.vi_pending_g = false;
    }

    fn vi_exit(&mut self) {
        self.vi_mode = false;
        self.vi_cursor = None;
        self.vi_anchor = None;
        self.vi_pending_g = false;
    }

    fn vi_apply_selection(&mut self) {
        let Some(cursor) = self.vi_cursor else { return };
        let Some(anchor) = self.vi_anchor else { return };
        let last_col = self.pane.size.0.saturating_sub(1) as u16;
        let (a, b) = if self.vi_anchor_lines {
            (
                (0u16, anchor.0.min(cursor.0)),
                (last_col, anchor.0.max(cursor.0)),
            )
        } else {
            ((anchor.1, anchor.0), (cursor.1, cursor.0))
        };
        self.pane.term.lock().unwrap().set_selection(Some((a, b, false)));
    }

    fn vi_ensure_visible(&mut self) {
        let Some((row, _)) = self.vi_cursor else { return };
        let (total, offset, len) = self.pane.term.lock().unwrap().scrollbar();
        if total == 0 || len == 0 {
            return;
        }
        let row = row as u64;
        if row < offset {
            self.pane.term.lock().unwrap().scroll_row(row);
        } else if row >= offset + len {
            self.pane.term.lock().unwrap().scroll_row(row + 1 - len);
        }
    }

    fn vi_line(&self, row: u32) -> Vec<char> {
        let cols = self.pane.size.0.min(u16::MAX as usize) as u16;
        self.pane.term.lock().unwrap().line_text_screen(row, cols).chars().collect()
    }

    fn vi_motion(&mut self, m: ViMotion) {
        use ViMotion::*;
        let Some((mut row, mut col)) = self.vi_cursor else { return };
        let cols = self.pane.size.0.max(1) as u16;
        let total = self.pane.term.lock().unwrap().total_rows() as u32;
        if total == 0 {
            return;
        }
        let last_row = total - 1;
        let clamp_col = |c: u16| c.min(cols - 1);
        match m {
            Up => row = row.saturating_sub(1),
            Down => row = (row + 1).min(last_row),
            Left => col = col.saturating_sub(1),
            Right => col = clamp_col(col + 1),
            First => col = 0,
            Last => col = cols - 1,
            FirstOccupied => {
                let text = self.vi_line(row);
                col = text.iter().position(|c| *c != ' ').map(|i| i as u16).unwrap_or(0);
            }
            High | Middle | Low => {
                let (_, offset, len) = self.pane.term.lock().unwrap().scrollbar();
                row = match m {
                    High => offset as u32,
                    Middle => (offset + len / 2).min(last_row as u64) as u32,
                    _ => (offset + len.saturating_sub(1)).min(last_row as u64) as u32,
                };
            }
            WordRight | SemanticRight => {
                let (r, c) = vi_word_right(&self.vi_line(row), row, col, last_row, cols, m == SemanticRight);
                row = r;
                col = c;
            }
            WordLeft | SemanticLeft => {
                let (r, c) = vi_word_left(self, row, col, m == SemanticLeft);
                row = r;
                col = c;
            }
            SemanticLeftEnd | WordLeftEnd => {
                let (r, c) = vi_word_left(self, row, col, m == SemanticLeftEnd);
                row = r;
                col = c;
            }
            WordRightEnd | SemanticRightEnd => {
                let text = self.vi_line(row);
                let mut c = col as usize;
                while c + 1 < text.len() && text[c + 1] == ' ' {
                    c += 1;
                }
                if c >= text.len().saturating_sub(1) {
                    row = (row + 1).min(last_row);
                    col = 0;
                } else {
                    col = c as u16;
                }
            }
            Bracket => {
                if let Some((r, c)) = vi_bracket(self, row, col, last_row) {
                    row = r;
                    col = c;
                }
            }
            ParagraphUp => {
                let mut r = row;
                while r > 0 {
                    r -= 1;
                    if self.vi_line(r).iter().all(|c| *c == ' ') {
                        break;
                    }
                }
                row = r;
            }
            ParagraphDown => {
                let mut r = row;
                while r < last_row {
                    r += 1;
                    if self.vi_line(r).iter().all(|c| *c == ' ') {
                        break;
                    }
                }
                row = r;
            }
        }
        self.vi_cursor = Some((row.min(last_row), clamp_col(col)));
        self.vi_ensure_visible();
        if self.vi_anchor.is_some() {
            self.vi_apply_selection();
        }
    }

    /// Returns true when consumed.
    fn handle_vi_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let key = ks.key.as_str();
        if self.vi_pending_g {
            self.vi_pending_g = false;
            if key == "g" {
                self.vi_cursor = Some((0, 0));
                self.vi_ensure_visible();
                if self.vi_anchor.is_some() {
                    self.vi_apply_selection();
                }
                cx.notify();
                return true;
            }
        }
        if key == "escape" {
            self.vi_exit();
            cx.notify();
            return true;
        }
        if ks.key.chars().count() == 1 {
            let c = ks.key.chars().next().unwrap();
            if c == '/' {
                self.find_open = true;
                cx.notify();
                return true;
            }
            if c == 'v' {
                if ks.modifiers.shift {
                    // V: whole-line selection anchored at the cursor line.
                    if self.vi_anchor.is_some() && self.vi_anchor_lines {
                        self.vi_anchor = None;
                        self.pane.term.lock().unwrap().clear_selection();
                    } else if let Some((row, _)) = self.vi_cursor {
                        self.vi_anchor_lines = true;
                        self.vi_anchor = Some((row, 0));
                        self.vi_apply_selection();
                    }
                } else if self.vi_anchor.is_some() && !self.vi_anchor_lines {
                    self.vi_anchor = None;
                    self.pane.term.lock().unwrap().clear_selection();
                } else if let Some((row, col)) = self.vi_cursor {
                    self.vi_anchor_lines = false;
                    self.vi_anchor = Some((row, col));
                    self.vi_apply_selection();
                }
                cx.notify();
                return true;
            }
            if c == 'y' && !ks.modifiers.shift {
                let has_sel = self.vi_anchor.is_some();
                if !has_sel {
                    // yy: yank the current line.
                    if let Some((row, _)) = self.vi_cursor {
                        let last = self.pane.size.0.saturating_sub(1) as u16;
                        self.pane.term.lock().unwrap().set_selection(Some(((0, row), (last, row), false)));
                    }
                } else {
                    self.vi_apply_selection();
                }
                if self.pane.copy_selection(cx) {
                    self.pane.term.lock().unwrap().clear_selection();
                }
                self.vi_anchor = None;
                cx.notify();
                return true;
            }
            let upper = ks.modifiers.shift
                || ks.key_char.as_deref().is_some_and(|s| s.chars().next().is_some_and(|x| x.is_uppercase()));
            let motion = match (c, upper) {
                ('h', false) => Some(ViMotion::Left),
                ('j', false) => Some(ViMotion::Down),
                ('k', false) => Some(ViMotion::Up),
                ('l', false) => Some(ViMotion::Right),
                ('w', false) => Some(ViMotion::WordRight),
                ('b', false) => Some(ViMotion::WordLeft),
                ('e', false) => Some(ViMotion::SemanticRightEnd),
                ('W', _) => Some(ViMotion::WordRight),
                ('B', _) => Some(ViMotion::WordLeft),
                ('0', false) | ('^', false) => Some(ViMotion::FirstOccupied),
                ('$', false) => Some(ViMotion::Last),
                ('H', _) => Some(ViMotion::High),
                ('M', _) => Some(ViMotion::Middle),
                ('L', _) => Some(ViMotion::Low),
                ('{', _) => Some(ViMotion::ParagraphUp),
                ('}', _) => Some(ViMotion::ParagraphDown),
                ('%', _) => Some(ViMotion::Bracket),
                ('g', false) => {
                    self.vi_pending_g = true;
                    cx.notify();
                    return true;
                }
                _ => None,
            };
            if let Some(motion) = motion {
                self.vi_motion(motion);
                cx.notify();
                return true;
            }
            return false;
        }
        let motion = match key {
            "enter" => Some(ViMotion::Down),
            "up" => Some(ViMotion::Up),
            "down" => Some(ViMotion::Down),
            "left" => Some(ViMotion::Left),
            "right" => Some(ViMotion::Right),
            "pageup" => Some(ViMotion::High),
            "pagedown" => Some(ViMotion::Low),
            _ => None,
        };
        match motion {
            Some(motion) => {
                self.vi_motion(motion);
                cx.notify();
                true
            }
            None => false,
        }
    }

    // ── keyboard ───────────────────────────────────────────────────────────

    /// Returns true when the keystroke was consumed by the terminal.
    fn handle_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let ks = &ev.keystroke;
        // copy with a selection, clear with primary-K (macOS Cmd-K),
        // find (Cmd-F), per-pane zoom (Cmd+=/-/0).
        if primary(&ks.modifiers) && !ks.modifiers.control && !ks.modifiers.alt {
            match ks.key.as_str() {
                "c" => {
                    if self.pane.copy_selection(cx) {
                        return true;
                    }
                }
                "k" if MAC => {
                    self.pane.write(b"\x0c".to_vec());
                    cx.notify();
                    return true;
                }
                "v" => return false, // TermPaste action handles it
                "f" => {
                    self.find_open = !self.find_open;
                    if self.find_open {
                        self.find_apply_needle();
                    } else {
                        self.pane.term.lock().unwrap().search_set_needle(&[]);
                    }
                    cx.notify();
                    return true;
                }
                "=" | "+" | "equal" => {
                    self.font_scale = (self.font_scale * 1.15).clamp(0.5, 3.0);
                    cx.notify();
                    return true;
                }
                "-" | "minus" => {
                    self.font_scale = (self.font_scale / 1.15).clamp(0.5, 3.0);
                    cx.notify();
                    return true;
                }
                "0" => {
                    self.font_scale = 1.0;
                    cx.notify();
                    return true;
                }
                "up" => {
                    self.jump_prompt(-1);
                    cx.notify();
                    return true;
                }
                "down" => {
                    self.jump_prompt(1);
                    cx.notify();
                    return true;
                }
                _ => {}
            }
        }
        // Vi copy-mode toggle: Ctrl+Shift+Space (Cmd+Shift+Space on macOS).
        if ks.key == "space"
            && ((ks.modifiers.control && ks.modifiers.shift) || (MAC && ks.modifiers.platform && ks.modifiers.shift))
        {
            if self.vi_mode {
                self.vi_exit();
            } else {
                self.vi_enter();
            }
            cx.notify();
            return true;
        }
        if self.menu.is_some() && ks.key == "escape" {
            self.menu = None;
            self.menu_hover = None;
            cx.notify();
            return true;
        }
        if self.find_open {
            match ks.key.as_str() {
                "escape" => {
                    self.find_open = false;
                    self.pane.term.lock().unwrap().search_set_needle(&[]);
                    cx.notify();
                    return true;
                }
                "enter" => {
                    self.find_step(if ks.modifiers.shift { -1 } else { 1 });
                    cx.notify();
                    return true;
                }
                "down" => {
                    self.find_step(1);
                    cx.notify();
                    return true;
                }
                "up" => {
                    self.find_step(-1);
                    cx.notify();
                    return true;
                }
                "backspace" => {
                    self.find_query.pop();
                    self.find_apply_needle();
                    cx.notify();
                    return true;
                }
                _ if !ks.modifiers.platform && !ks.modifiers.control && !ks.modifiers.alt => {
                    let text = ks
                        .key_char
                        .clone()
                        .filter(|s| !s.is_empty())
                        .or_else(|| (ks.key.chars().count() == 1).then(|| ks.key.clone()));
                    if let Some(text) = text {
                        self.find_query.push_str(&text);
                        self.find_apply_needle();
                        cx.notify();
                        return true;
                    }
                }
                _ => {}
            }
        }
        if self.vi_mode {
            self.handle_vi_key(ks, cx);
            return true;
        }
        // Printable text goes through the IME path below, except where the
        // encoder must see it: Ctrl/Alt combos, and macOS Option+key when
        // the app enabled kitty disambiguation (kitty flags != 0).
        let m = &ks.modifiers;
        if m.platform {
            return false; // app shortcuts (macOS Cmd / Win key)
        }
        let single = ks.key.chars().count() == 1;
        if MAC && m.alt && single && !m.control {
            if self.pane.term.lock().unwrap().kitty_flags() == 0 {
                return false; // Option composes via IME
            }
        }
        let action = if self.pressed.contains(&ks.key) { 2 } else { 1 };
        self.pressed.insert(ks.key.clone());
        match self.encode_via_lib(ks, action) {
            Some(bytes) => {
                self.marked.clear();
                self.clear_selection();
                self.pane.term.lock().unwrap().scroll_bottom();
                self.pane.write(bytes);
                cx.notify();
                true
            }
            None => false,
        }
    }

    fn encode_via_lib(&mut self, ks: &Keystroke, action: u32) -> Option<Vec<u8>> {
        let m = &ks.modifiers;
        // Plain printable input belongs to the IME (composition).
        if !m.control && !m.alt && action == 1 {
            let printable = (ks.key.chars().count() == 1 && ks.key_char.as_deref().is_some_and(|s| !s.is_empty()))
                || ks.key == "space";
            if printable {
                return None;
            }
        }
        let key = gpui_key_code(ks)?;
        let mods = (m.shift as u32) * ghostty::MODS_SHIFT
            + (m.control as u32) * ghostty::MODS_CTRL
            + (m.alt as u32) * ghostty::MODS_ALT
            + (m.platform as u32) * ghostty::MODS_SUPER;
        let unshifted = unshifted_codepoint(ks);
        let utf8: Vec<u8> = if action == 1 {
            ks.key_char.clone().unwrap_or_default().into_bytes()
        } else {
            Vec::new()
        };
        self.pane.term.lock().unwrap().encode_key(action, key, mods, unshifted, &utf8)
    }

    /// Kitty key-release events (only encoded when the app asked for them).
    fn handle_key_up(&mut self, ev: &KeyUpEvent, cx: &mut Context<Self>) -> bool {
        if !self.pressed.remove(&ev.keystroke.key) {
            return false;
        }
        match self.encode_via_lib(&ev.keystroke, 0) {
            Some(bytes) => {
                self.pane.write(bytes);
                cx.notify();
                true
            }
            None => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
enum ViMotion {
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
    FirstOccupied,
    High,
    Middle,
    Low,
    SemanticLeft,
    SemanticRight,
    SemanticLeftEnd,
    SemanticRightEnd,
    WordLeft,
    WordRight,
    WordLeftEnd,
    WordRightEnd,
    Bracket,
    ParagraphUp,
    ParagraphDown,
}

fn char_class(c: char, semantic: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if semantic && ",│`|:\"'()[]{}<>".contains(c) {
        1
    } else {
        2
    }
}

fn vi_word_right(text: &[char], row: u32, col: u16, last_row: u32, cols: u16, semantic: bool) -> (u32, u16) {
    let mut c = col as usize;
    // Skip current class run (except whitespace, which we also skip).
    if c < text.len() {
        let k = char_class(text[c], semantic);
        while c < text.len() && char_class(text[c], semantic) == k {
            c += 1;
        }
        while c < text.len() && text[c] == ' ' {
            c += 1;
        }
    }
    if c >= text.len() {
        ((row + 1).min(last_row), 0)
    } else {
        (row, c.min(cols as usize - 1) as u16)
    }
}

fn vi_word_left(view: &TermView, row: u32, col: u16, semantic: bool) -> (u32, u16) {
    let mut r = row;
    let mut c = col as usize;
    loop {
        let text = view.vi_line(r);
        if c == 0 {
            if r == 0 {
                return (r, 0);
            }
            r -= 1;
            let prev = view.vi_line(r);
            c = prev.len().saturating_sub(1);
            // Trim trailing spaces of the previous line.
            while c > 0 && prev[c] == ' ' {
                c -= 1;
            }
            if prev.is_empty() {
                continue;
            }
            // Fall through to word-start scan on prev line.
            let k = char_class(prev[c.min(prev.len() - 1)], semantic);
            while c > 0 && char_class(prev[c - 1], semantic) == k {
                c -= 1;
            }
            return (r, c as u16);
        }
        let k = char_class(text[c - 1], semantic);
        // Skip whitespace leftwards first.
        while c > 0 && text[c - 1] == ' ' {
            c -= 1;
        }
        if c == 0 {
            continue;
        }
        let k2 = char_class(text[c - 1], semantic);
        let _ = k;
        while c > 0 && char_class(text[c - 1], semantic) == k2 {
            c -= 1;
        }
        return (r, c as u16);
    }
}

fn vi_bracket(view: &TermView, row: u32, col: u16, last_row: u32) -> Option<(u32, u16)> {
    let text: Vec<char> = view.vi_line(row).iter().copied().collect();
    let start = text.get(col as usize).copied().filter(|c| "()[]{}".contains(*c))?;
    let close = match start {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        ')' => '(',
        ']' => '[',
        '}' => '{',
        _ => return None,
    };
    let forward = "()[]{}".contains(start) && matches!(start, '(' | '[' | '{');
    let mut depth = 0i32;
    let mut r = row;
    let mut c = col as i64;
    loop {
        let line = view.vi_line(r);
        if forward {
            while c < line.len() as i64 {
                let ch = line[c as usize];
                if ch == start {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some((r, c as u16));
                    }
                }
                c += 1;
            }
            if r >= last_row {
                return None;
            }
            r += 1;
            c = 0;
        } else {
            while c >= 0 {
                let ch = line[c as usize];
                if ch == start {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some((r, c as u16));
                    }
                }
                c -= 1;
            }
            if r == 0 {
                return None;
            }
            r -= 1;
            c = view.vi_line(r).len() as i64 - 1;
        }
    }
}

impl Focusable for TermView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TermView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let total = self.marked_utf16_len();
        let start = range_utf16.start.min(total);
        let end = range_utf16.end.min(total).max(start);
        actual_range.replace(start..end);
        let s = crate::input::to_utf8_offset(&self.marked, start);
        let e = crate::input::to_utf8_offset(&self.marked, end);
        Some(self.marked[s..e].to_string())
    }

    fn selected_text_range(&mut self, _ignore: bool, _window: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        let len = self.marked_utf16_len();
        Some(UTF16Selection { range: len..len, reversed: false })
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.marked_utf16_len())
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        if self.marked.is_empty() { None } else { Some(0..self.marked_utf16_len()) }
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        if !self.marked.is_empty() {
            let text = std::mem::take(&mut self.marked);
            self.send_text(&text, _cx);
        }
    }

    fn replace_text_in_range(&mut self, _range: Option<Range<usize>>, new_text: &str, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        if new_text.is_empty() {
            return;
        }
        self.send_text(new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _selected: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = new_text.to_string();
        cx.notify();
    }

    fn bounds_for_range(&mut self, _range: Range<usize>, bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(self.last_cursor_rect.unwrap_or(bounds))
    }

    fn character_index_for_point(&mut self, _point: Point<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.marked_utf16_len())
    }
}

// ── element ────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct TermCtx {
    pub theme: Theme,
    pub font_size: f32,
    pub copy_on_select: bool,
}

struct TermElement {
    view: Entity<TermView>,
    ctx: TermCtx,
}

struct TermPrepaint {
    quads: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    stroke_quads: Vec<PaintQuad>,
    /// (dest bounds, image, z) sorted by z.
    images: Vec<(Bounds<Pixels>, Arc<gpui::RenderImage>, i32)>,
}

type RowCell = (usize, String, Col, Col, ghostty::CellAttrs, Option<Col>, bool, u16);

impl Element for TermElement {
    type RequestLayoutState = ();
    type PrepaintState = TermPrepaint;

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
        let th = &self.ctx.theme;
        let font_size = self.ctx.font_size * self.view.read(cx).font_scale;
        let copy_on_select = self.ctx.copy_on_select;
        let mut mono = crate::icons::mono_font();
        mono.fallbacks = Some(gpui::FontFallbacks::from_fonts(vec![
            "Apple Color Emoji".to_string(),
            "Noto Color Emoji".to_string(),
            "JetBrainsMono Nerd Font".to_string(),
            "Symbols Nerd Font".to_string(),
            "Menlo".to_string(),
            "DejaVu Sans".to_string(),
        ]));
        let cw = {
            let mrun = TextRun { len: 1, font: mono.clone(), color: th.text, background_color: None, underline: None, strikethrough: None };
            let mline = window.text_system().shape_line(SharedString::from("M"), px(font_size), &[mrun], None);
            f32::from(mline.width).max(1.0)
        };
        let ch = (font_size * 1.4).round();
        let pad = 10.0;
        let inner = Bounds::from_corners(
            point(bounds.left() + px(pad), bounds.top() + px(pad)),
            point(bounds.right() - px(pad), bounds.bottom() - px(pad)),
        );
        let cols = (f32::from(inner.right() - inner.left()) / cw).floor() as usize;
        let lines_n = (f32::from(inner.bottom() - inner.top()) / ch).floor() as usize;

        let focused = self.view.read(cx).focus_handle.is_focused(window);
        let (frame, matches, find_total, find_idx, images, exited_label, blinking_now) = self.view.update(cx, |v, _cx| {
            v.pane.resize(cols, lines_n, (cw, ch));
            v.pane.ensure_started();
            v.copy_on_select = copy_on_select;
            if focused {
                v.pane.bell_unseen = false;
            }
            // Focus reporting (ESC[I / ESC[O) + drop transient input state on blur.
            if v.was_focused != focused {
                v.was_focused = focused;
                if !focused {
                    v.pressed.clear();
                    v.marked.clear();
                }
            }
            let focus_reporting = v.pane.term.lock().unwrap().focus_reporting();
            if !focus_reporting {
                v.focus_sent = false;
            } else if focused && !v.focus_sent {
                v.focus_sent = true;
                v.pane.write(b"\x1b[I".to_vec());
            } else if !focused && v.focus_sent {
                v.focus_sent = false;
                v.pane.write(b"\x1b[O".to_vec());
            }
            v.last_bounds = Some(bounds);
            v.last_inner = Some(inner.origin);
            v.last_cw = cw;
            v.last_ch = ch;
            let (frame, matches, total, idx, images) = {
                let mut t = v.pane.term.lock().unwrap();
                t.set_mouse_size(
                    (cols as f32 * cw) as u32,
                    (lines_n as f32 * ch) as u32,
                    cw.max(1.0) as u32,
                    ch.max(1.0) as u32,
                );
                if v.find_open {
                    t.search_feed();
                }
                let frame = t.snapshot();
                // Resolve kitty graphics placements to cached textures.
                let mut images: Vec<(Bounds<Pixels>, Arc<gpui::RenderImage>, i32)> = Vec::new();
                if v.image_cache.len() > 64 {
                    v.image_cache.clear();
                }
                for p in &frame.images {
                    let key = (p.image_id, p.generation);
                    if !v.image_cache.contains_key(&key) {
                        if let Some((w, h, px, fmt)) = t.image_pixels(p.image_id) {
                            let rgba: Vec<u8> = if fmt == 0 {
                                let mut out = Vec::with_capacity((w * h * 4) as usize);
                                for c in px.chunks_exact(3) {
                                    out.extend_from_slice(c);
                                    out.push(255);
                                }
                                out
                            } else {
                                px
                            };
                            if w > 0 && h > 0 && rgba.len() == (w * h * 4) as usize {
                                if let Some(buf) = image::ImageBuffer::from_raw(w, h, rgba) {
                                    let img = Arc::new(gpui::RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
                                    v.image_cache.insert(key, img);
                                }
                            }
                        }
                    }
                    if let Some(img) = v.image_cache.get(&key) {
                        let dest = Bounds::new(
                            point(
                                inner.left() + px(p.col as f32 * cw) + px(p.cell_offset_x as f32),
                                inner.top() + px(p.row as f32 * ch) + px(p.cell_offset_y as f32),
                            ),
                            size(px(p.cols as f32 * cw), px(p.rows as f32 * ch)),
                        );
                        // Paint order key: lib layers (0/1 below text, 2 above).
                        images.push((dest, img.clone(), if p.layer >= 2 { 1 } else { -1 }));
                    }
                }
                images.sort_by_key(|(_, _, z)| *z);
                if v.find_open {
                    let m = t.search_viewport_matches();
                    let total = t.search_total();
                    let idx = t.search_selected_index();
                    (frame, m, total, idx, images)
                } else {
                    (frame, Vec::new(), 0, 0, images)
                }
            };
            // Remember absolute cursor for vi-mode entry.
            if let Some((cx_, cy_, _, _)) = frame.cursor {
                v.last_cursor_abs = Some((frame.scrollbar.1 as u32 + cy_ as u32, cx_));
            }
            v.last_scroll_offset = frame.scrollbar.1;
            let blinking_now = frame.cursor.is_some_and(|c| c.3);
            let exited_label = match &v.pane.start_error {
                Some(e) => Some(format!("couldn't start shell: {e}")),
                None if v.pane.exited => Some("[process exited]".to_string()),
                None => None,
            };
            (frame, matches, total, idx, images, exited_label, blinking_now)
        });
        self.view.update(cx, |v, _| v.blinking = blinking_now);
        let blink_visible = !blinking_now || self.view.read(cx).blink_on;
        let vi_mode_now = self.view.read(cx).vi_mode;
        let vi_cursor_abs = self.view.read(cx).vi_cursor;

        let pal16 = ansi16(th.dark);
        let default_fg = if frame.default_fg != frame.factory_fg { rgb(frame.default_fg) } else { th.text };
        let default_bg = if frame.default_bg != frame.factory_bg { rgb(frame.default_bg) } else { th.side };
        let resolve_pal = |pal: Option<u8>, resolved: Rgb, bold: bool| -> Col {
            match pal {
                Some(i) if (i as usize) < 16 => {
                    let idx = if bold && i < 8 { (i + 8) as usize } else { i as usize };
                    pal16[idx]
                }
                Some(i) => rgb(frame.palette[i as usize]),
                None => rgb(resolved),
            }
        };

        // Find matches grouped by viewport row for highlighting.
        let mut match_by_row: HashMap<u32, Vec<(u16, u16)>> = HashMap::new();
        for ((sx, sy), (ex, ey)) in &matches {
            if sy == ey {
                match_by_row.entry(*sy).or_default().push((*sx, *ex));
            } else {
                match_by_row.entry(*sy).or_default().push((*sx, u16::MAX));
                let mut r = sy + 1;
                while r < *ey {
                    match_by_row.entry(r).or_default().push((0, u16::MAX));
                    r += 1;
                }
                match_by_row.entry(*ey).or_default().push((0, *ex));
            }
        }

        let mut rows: Vec<Vec<RowCell>> = Vec::with_capacity(frame.rows.len());
        for (ry, row) in frame.rows.iter().enumerate() {
            let mut cells: Vec<RowCell> = Vec::with_capacity(row.len());
            for cell in row {
                // Inverse cells swap fg/bg at extraction, so their "default"
                // flags refer to the opposite default color. Mapping both to
                // default_fg/default_bg would un-invert them (invisible on
                // apps like pi that draw their cursor as an inverted space).
                let inv = cell.attrs.inverse;
                let mut fg = if cell.fg_is_default {
                    if inv { default_bg } else { default_fg }
                } else {
                    resolve_pal(cell.fg_pal, cell.fg, cell.attrs.bold)
                };
                let mut bg = if cell.bg_is_default {
                    if inv { default_fg } else { default_bg }
                } else {
                    resolve_pal(cell.bg_pal, cell.bg, false)
                };
                if cell.attrs.dim {
                    fg = mul_alpha(fg, 0.66);
                }
                let in_match = match_by_row
                    .get(&(ry as u32))
                    .is_some_and(|segs| segs.iter().any(|(a, b)| cell.col >= *a && cell.col <= *b));
                if in_match && cell.selected {
                    bg = th.accent;
                    fg = th.badge_fg;
                } else if in_match {
                    bg = blend(default_bg, th.find_match);
                } else if cell.selected {
                    bg = if th.selection.a < 1.0 { blend(default_bg, th.selection) } else { th.selection };
                }
                // Blank cells (cursor movement padding, cleared areas) have
                // an empty grapheme; they must render as spaces or the
                // spacing between text runs collapses.
                let grapheme = if cell.attrs.hidden || cell.grapheme.is_empty() {
                    " ".to_string()
                } else {
                    cell.grapheme.clone()
                };
                cells.push((
                    cell.col as usize,
                    grapheme,
                    fg,
                    bg,
                    cell.attrs,
                    cell.ul_color.map(rgb),
                    cell.hyperlink,
                    cell.width,
                ));
            }
            rows.push(cells);
        }

        // Cursor (ghostty viewport coords; suppressed in vi mode).
        let vi_viewport = if vi_mode_now {
            vi_cursor_abs.and_then(|(arow, acol)| {
                let off = frame.scrollbar.1 as u32;
                (arow >= off && arow < off + frame.rows.len() as u32).then_some((acol, (arow - off) as u16))
            })
        } else {
            None
        };
        let cursor_rect = if vi_mode_now {
            vi_viewport.map(|(x, y)| {
                (
                    Bounds::new(point(inner.left() + px(x as f32 * cw), inner.top() + px(y as f32 * ch)), size(px(cw), px(ch))),
                    CursorShape::HollowBlock,
                )
            })
        } else if blink_visible {
            frame.cursor.map(|(x, y, shape, _)| {
                (
                    Bounds::new(point(inner.left() + px(x as f32 * cw), inner.top() + px(y as f32 * ch)), size(px(cw), px(ch))),
                    shape,
                )
            })
        } else {
            None
        };
        // Focused block cursor: invert the glyph cell (non-vi only).
        if !vi_mode_now && focused && blink_visible {
            if let Some((x, y, CursorShape::Block, _)) = frame.cursor {
                if let Some(row) = rows.get_mut(y as usize) {
                    let target = if row.iter().any(|c| c.0 == x as usize) { x as usize } else { (x as usize).saturating_sub(1) };
                    if let Some(cell) = row.iter_mut().find(|c| c.0 == target) {
                        std::mem::swap(&mut cell.2, &mut cell.3);
                    }
                }
            }
        }

        let mut quads: Vec<PaintQuad> = vec![];
        let mut stroke_quads: Vec<PaintQuad> = vec![];
        let mut draw_lines: Vec<(Point<Pixels>, ShapedLine)> = vec![];
        quads.push(fill(bounds, th.side));

        for (r, cells) in rows.iter().enumerate() {
            let y = f32::from(inner.top()) + r as f32 * ch;
            // Merge contiguous same-background cells into single quads.
            let mut bi = 0;
            while bi < cells.len() {
                let (c0, _, _, bg0, _, _, _, w0) = cells[bi];
                // Default-bg cells need no quad unless their bg was changed
                // by selection/find/cursor-inversion (those differ from
                // default_bg or sit in rows we track via bg != th.side).
                if bg0 == default_bg && bg0 == th.side {
                    bi += 1;
                    continue;
                }
                let mut expect = c0;
                let mut bj = bi;
                while bj < cells.len() {
                    let (c, _, _, bg, _, _, _, w) = cells[bj];
                    if c != expect || bg != bg0 {
                        break;
                    }
                    expect = c + w as usize;
                    bj += 1;
                }
                let w = (expect - c0) as f32 * cw;
                quads.push(fill(Bounds::new(point(inner.left() + px(c0 as f32 * cw), px(y)), size(px(w + 0.5), px(ch))), bg0));
                bi = bj;
                let _ = w0;
            }
            let mut i = 0;
            while i < cells.len() {
                let (c0, _, fg, _, fl, ul0, hl0, _) = &cells[i];
                let (c0, fg, ul0, hl0) = (*c0, *fg, *ul0, *hl0);
                let (italic, bold) = (fl.italic, fl.bold);
                let mut text = String::new();
                let mut j = i;
                let mut expect = c0;
                while j < cells.len() {
                    let (c, g, f2, _, fl2, ul2, hl2, w2) = &cells[j];
                    if (*c != expect
                        || *f2 != fg
                        || *ul2 != ul0
                        || *hl2 != hl0
                        || fl2.italic != italic
                        || fl2.bold != bold
                        || *w2 == 2
                        || (j > i && cells[j - 1].4.bold == fl2.bold && cells[j - 1].7 == 2))
                        && j > i
                    {
                        break;
                    }
                    text.push_str(g);
                    expect = c + *w2 as usize;
                    j += 1;
                    if *w2 == 2 {
                        break;
                    }
                }
                let trimmed = text.trim_end();
                if !trimmed.is_empty() {
                    let mut f = mono.clone();
                    if bold {
                        f = f.bold();
                    }
                    if italic {
                        f = f.italic();
                    }
                    let run = TextRun { len: trimmed.len(), font: f, color: fg, background_color: None, underline: None, strikethrough: None };
                    let shaped = window.text_system().shape_line(SharedString::from(trimmed.to_string()), px(font_size), &[run], None);
                    draw_lines.push((point(inner.left() + px(c0 as f32 * cw), px(y)), shaped));
                }
                let hover_cell = self.view.read(cx).hover_cell;
                for k in i..j {
                    let (c, _, f2, _, fl2, ul2, hl2, _) = &cells[k];
                    let hovered_link = *hl2 && hover_cell == Some((*c, r));
                    if fl2.underline > 0 || hovered_link {
                        let ucol = (*ul2).unwrap_or(if hovered_link { th.link } else { *f2 });
                        quads.push(fill(Bounds::new(point(inner.left() + px(*c as f32 * cw), px(y + ch - 2.0)), size(px(cw), px(1.0))), ucol));
                    }
                    if fl2.strike {
                        quads.push(fill(Bounds::new(point(inner.left() + px(*c as f32 * cw), px(y + ch / 2.0)), size(px(cw), px(1.0))), *f2));
                    }
                }
                i = j.max(i + 1);
            }
        }

        // IME preedit preview at the cursor while composing.
        {
            let marked_text = self.view.read(cx).marked.clone();
            if !marked_text.is_empty() {
                if let Some((cr, _)) = cursor_rect {
                    quads.push(fill(cr, th.selection));
                    let run = TextRun { len: marked_text.len(), font: mono.clone(), color: th.text, background_color: None, underline: None, strikethrough: None };
                    let shaped = window.text_system().shape_line(SharedString::from(marked_text), px(font_size), &[run], None);
                    draw_lines.push((cr.origin, shaped));
                }
            }
        }

        if let Some((cr, shape)) = cursor_rect {
            let c = th.cursor;
            match (shape, focused) {
                (_, false) | (CursorShape::HollowBlock, _) => {
                    stroke_quads.push(quad(cr, px(0.0), gpui::transparent_black(), px(1.0), c, Default::default()));
                }
                (CursorShape::Bar, _) => quads.push(fill(Bounds::new(cr.origin, size(px(2.0), cr.size.height)), c)),
                (CursorShape::Underline, _) => quads.push(fill(Bounds::new(point(cr.left(), cr.bottom() - px(2.0)), size(cr.size.width, px(2.0))), c)),
                (CursorShape::Block, _) => {}
            }
            self.view.update(cx, |v, _| v.last_cursor_rect = Some(cr));
        }

        if self.view.read(cx).bell_at.is_some_and(|at| at.elapsed() < Duration::from_millis(180)) {
            stroke_quads.push(quad(bounds, px(0.0), gpui::transparent_black(), px(2.0), th.accent, Default::default()));
        }

        // Scrollbar thumb in the right padding when there is history.
        {
            let (total, offset, len) = frame.scrollbar;
            if total > len && total > 0 {
                let track = Bounds::new(point(bounds.right() - px(8.0), inner.top()), size(px(4.0), inner.bottom() - inner.top()));
                quads.push(fill(track, mul_alpha(th.text, 0.08)));
                let track_h = inner.bottom() - inner.top();
                let thumb_h = (track_h * (len as f32 / total as f32)).max(px(24.0));
                let thumb_y = inner.top() + track_h * (offset as f32 / total as f32);
                quads.push(fill(Bounds::new(point(track.left(), thumb_y), size(px(4.0), thumb_h)), mul_alpha(th.text, 0.35)));
            }
        }

        // Right-click context menu.
        if let Some(origin) = self.view.read(cx).menu {
            let hover = self.view.read(cx).menu_hover;
            let h = 4.0 + TermView::MENU_ITEMS.len() as f32 * TermView::MENU_ITEM_H + 4.0;
            let mb = Bounds::new(origin, size(px(TermView::MENU_W), px(h)));
            quads.push(quad(mb, px(6.0), th.panel, px(1.0), th.border, Default::default()));
            for (i, item) in TermView::MENU_ITEMS.iter().enumerate() {
                let iy = origin.y + px(4.0 + i as f32 * TermView::MENU_ITEM_H);
                if hover == Some(i) {
                    quads.push(fill(Bounds::new(point(origin.x + px(4.0), iy), size(px(TermView::MENU_W - 8.0), px(TermView::MENU_ITEM_H))), th.hover));
                }
                let run = TextRun { len: item.len(), font: font(crate::icons::UI_FAMILY), color: th.text, background_color: None, underline: None, strikethrough: None };
                let shaped = window.text_system().shape_line(SharedString::from(*item), px(12.5), &[run], None);
                draw_lines.push((point(origin.x + px(10.0), iy + px((TermView::MENU_ITEM_H - 12.5 * 1.4) / 2.0)), shaped));
            }
        }

        let find_is_open = self.view.read(cx).find_open;
        if find_is_open {
            let query = self.view.read(cx).find_query.clone();
            let bw = f32::from(bounds.right() - bounds.left());
            let bar_w = 300.0f32.min((bw - 20.0).max(120.0));
            let bar = Bounds::new(
                point((bounds.right() - px(bar_w) - px(10.0)).max(bounds.left() + px(8.0)), bounds.top() + px(8.0)),
                size(px(bar_w), px(28.0)),
            );
            quads.push(quad(bar, px(6.0), th.panel, px(1.0), th.border, Default::default()));
            let (text, tcol) = if query.is_empty() {
                ("Find".to_string(), th.dim)
            } else {
                (query.clone(), th.text)
            };
            let run = TextRun { len: text.len(), font: font(crate::icons::UI_FAMILY), color: tcol, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(text), px(12.5), &[run], None);
            let text_x = bar.left() + px(10.0);
            let text_y = bar.top() + px((28.0 - 12.5 * 1.4) / 2.0);
            draw_lines.push((point(text_x, text_y), shaped.clone()));
            if focused {
                quads.push(fill(Bounds::new(point(text_x + shaped.width, text_y + px(1.0)), size(px(1.5), px(14.0))), th.cursor));
            }
            if !query.is_empty() {
                let count = if find_total > 0 { format!("{}/{}", find_idx + 1, find_total) } else { "0/0".to_string() };
                let run = TextRun { len: count.len(), font: font(crate::icons::UI_FAMILY), color: th.dim, background_color: None, underline: None, strikethrough: None };
                let cs = window.text_system().shape_line(SharedString::from(count), px(12.0), &[run], None);
                draw_lines.push((point(bar.right() - px(10.0) - cs.width, text_y), cs));
            }
        }

        if vi_mode_now {
            let label = "vi mode — h/j/k/l, v, y · esc exits";
            let run = TextRun { len: label.len(), font: font(crate::icons::UI_FAMILY), color: th.accent, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(label), px(11.0), &[run], None);
            draw_lines.push((point(bounds.left() + px(10.0), bounds.bottom() - px(20.0)), shaped));
        }

        let (sb_total, sb_offset, sb_len) = frame.scrollbar;
        if !find_is_open && sb_offset > 0 {
            let label = format!("↑ {} lines", sb_offset);
            let run = TextRun { len: label.len(), font: font(crate::icons::UI_FAMILY), color: th.dim, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(label), px(11.0), &[run], None);
            let origin = point(bounds.right() - px(10.0) - shaped.width, bounds.top() + px(8.0));
            draw_lines.push((origin, shaped));
        }
        let _ = (sb_total, sb_len);
        if let Some(label) = &exited_label {
            let label = label.as_str();
            let run = TextRun { len: label.len(), font: font(crate::icons::UI_FAMILY), color: th.dim, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(label), px(12.0), &[run], None);
            let origin = point(bounds.center().x - shaped.width / 2.0, bounds.bottom() - px(18.0));
            draw_lines.push((origin, shaped));
        }

        TermPrepaint { quads, lines: draw_lines, stroke_quads, images }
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
        for (dest, img, z) in &prepaint.images {
            if *z < 0 {
                let _ = window.paint_image(*dest, *dest, Default::default(), img.clone(), 0, false);
            }
        }
        for (origin, line) in &prepaint.lines {
            let _ = line.paint(*origin, px(self.ctx.font_size * 1.4), gpui::TextAlign::Left, None, window, cx);
        }
        for (dest, img, z) in &prepaint.images {
            if *z >= 0 {
                let _ = window.paint_image(*dest, *dest, Default::default(), img.clone(), 0, false);
            }
        }
        for q in &prepaint.stroke_quads {
            window.paint_quad(q.clone());
        }
    }
}

fn blend(base: Col, over: Col) -> Col {
    let a = over.a;
    let b: gpui::Rgba = base.into();
    let o: gpui::Rgba = over.into();
    let lin = |x: f32, y: f32| (x * (1.0 - a) + y * a).clamp(0.0, 1.0);
    gpui::Hsla::from(gpui::Rgba { r: lin(b.r, o.r), g: lin(b.g, o.g), b: lin(b.b, o.b), a: 1.0 })
}

/// Plain-text URL under a column of `line` (chars are 1:1 cells here),
/// for Cmd-click on bare URLs. Returns the URL with display scheme.
fn plain_url_at(line: &str, col: usize) -> Option<String> {
    if !line.contains("://") && !line.contains("www.") {
        return None;
    }
    static URL_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = URL_RE.get_or_init(|| regex::Regex::new(r#"https?://[^\s"'<>]+|www\.[^\s"'<>]+"#).expect("url regex"));
    for m in re.find_iter(line) {
        let start_char = line[..m.start()].chars().count();
        let end_char = line[..m.end()].chars().count();
        if col < start_char || col >= end_char {
            continue;
        }
        let mut url = m.as_str().to_string();
        while url.chars().last().is_some_and(|c| matches!(c, '.' | ',' | ';' | ':' | '!' | '?')) {
            url.pop();
        }
        while url.ends_with(')') && url.matches(')').count() > url.matches('(').count() {
            url.pop();
        }
        if url.starts_with("www.") {
            url = format!("https://{url}");
        }
        return Some(url);
    }
    None
}

/// Map a GPUI keystroke to a libghostty-vt GhosttyKey value.
fn gpui_key_code(ks: &Keystroke) -> Option<u32> {
    use ghostty::keys as k;
    Some(match ks.key.as_str() {
        "escape" => k::ESCAPE,
        "enter" => k::ENTER,
        "tab" => k::TAB,
        "backspace" => k::BACKSPACE,
        "space" => k::SPACE,
        "up" => k::ARROW_UP,
        "down" => k::ARROW_DOWN,
        "right" => k::ARROW_RIGHT,
        "left" => k::ARROW_LEFT,
        "home" => k::HOME,
        "end" => k::END,
        "pageup" => k::PAGE_UP,
        "pagedown" => k::PAGE_DOWN,
        "delete" => k::DELETE,
        "insert" => k::INSERT,
        "minus" => k::MINUS,
        "equal" => k::EQUAL,
        _ => {
            let key = ks.key.as_str();
            if let Some(rest) = key.strip_prefix('f') {
                if let Ok(n) = rest.parse::<u32>() {
                    if (1..=25).contains(&n) {
                        return Some(k::function(n));
                    }
                }
            }
            if key.chars().count() != 1 {
                return None;
            }
            let c = key.chars().next().unwrap();
            if let Some(l) = k::letter(c) {
                l
            } else if c.is_ascii_digit() {
                k::digit(c as u32 - '0' as u32)
            } else {
                match c {
                    '`' => k::BACKQUOTE,
                    '\\' => k::BACKSLASH,
                    '[' => k::BRACKET_LEFT,
                    ']' => k::BRACKET_RIGHT,
                    ',' => k::COMMA,
                    '-' => k::MINUS,
                    '.' => k::PERIOD,
                    '\'' => k::QUOTE,
                    ';' => k::SEMICOLON,
                    '/' => k::SLASH,
                    '=' => k::EQUAL,
                    _ => return None,
                }
            }
        }
    })
}

fn unshifted_codepoint(ks: &Keystroke) -> u32 {
    match ks.key.as_str() {
        "space" => 32,
        _ => {
            if ks.key.chars().count() == 1 {
                ks.key.chars().next().map(|c| c.to_lowercase().next().unwrap_or('\0') as u32).unwrap_or(0)
            } else {
                0
            }
        }
    }
}

pub fn terminal_element(entity: Entity<TermView>, ctx: TermCtx, _window: &mut Window, _cx: &mut App) -> AnyElement {
    let (focus_handle, cursor_style) = {
        let v = entity.read(_cx);
        let style = if v.hover_link.is_some() {
            CursorStyle::PointingHand
        } else if v.pane.term.lock().unwrap().mouse_tracking() != 0 {
            CursorStyle::Arrow
        } else {
            CursorStyle::IBeam
        };
        (v.focus_handle.clone(), style)
    };
    let mut d = div()
        .relative()
        .flex_grow(1.)
        .flex_shrink(1.)
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .key_context("SlateTerminal")
        .track_focus(&focus_handle)
        .cursor(cursor_style)
        .child(TermElement { view: entity.clone(), ctx });
    {
        let e = entity.clone();
        d = d.on_action(move |_: &TermPaste, _w, cx| {
            let _ = e.update(cx, |v, cx| {
                if let Some(item) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    v.pane.paste(&item);
                    cx.notify();
                }
            });
        });
        let e = entity.clone();
        d = d.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_down(ev, window, cx));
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
        d = d.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_down(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_down(MouseButton::Middle, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_down(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_up(MouseButton::Right, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_up(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_up(MouseButton::Middle, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_up(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_up_out(MouseButton::Right, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_up(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_mouse_up_out(MouseButton::Middle, move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_mouse_up(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_scroll(move |ev, window, cx| {
            let _ = e.update(cx, |v, cx| v.on_scroll_wheel(ev, window, cx));
        });
        let e = entity.clone();
        d = d.on_key_down(move |ev, _window, cx| {
            let consumed = e.update(cx, |v, cx| v.handle_key(ev, cx));
            if consumed {
                cx.stop_propagation();
            }
        });
        let e = entity.clone();
        d = d.on_key_up(move |ev, _window, cx| {
            let consumed = e.update(cx, |v, cx| v.handle_key_up(ev, cx));
            if consumed {
                cx.stop_propagation();
            }
        });
    }
    d.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, m: Modifiers) -> Keystroke {
        Keystroke { modifiers: m, key: key.to_string(), key_char: None }
    }

    #[test]
    fn key_mapping() {
        use ghostty::keys as k;
        let n = Modifiers::default();
        assert_eq!(gpui_key_code(&ks("c", n)), Some(k::letter('c').unwrap()));
        assert_eq!(gpui_key_code(&ks("up", n)), Some(k::ARROW_UP));
        assert_eq!(gpui_key_code(&ks("f1", n)), Some(k::function(1)));
        assert_eq!(gpui_key_code(&ks("f12", n)), Some(k::function(12)));
        assert_eq!(gpui_key_code(&ks("escape", n)), Some(k::ESCAPE));
        assert_eq!(gpui_key_code(&ks("5", n)), Some(k::digit(5)));
        assert_eq!(gpui_key_code(&ks("-", n)), Some(k::MINUS));
        assert_eq!(gpui_key_code(&ks("minus", n)), Some(k::MINUS));
        assert_eq!(gpui_key_code(&ks("space", n)), Some(k::SPACE));
        assert_eq!(unshifted_codepoint(&ks("C", n)), 'c' as u32);
    }

    #[test]
    fn pane_full_stack_echo() {
        // Real PTY + parser thread + snapshot, headless.
        let mut pane = TermPane::spawn(&std::env::temp_dir()).unwrap();
        pane.resize(80, 24, (8.0, 16.0));
        pane.ensure_started();
        assert!(pane.start_error.is_none(), "start error: {:?}", pane.start_error);
        pane.write(b"echo ghostty-pty-ok\n".to_vec());
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut found = false;
        while Instant::now() < deadline {
            let frame = pane.term.lock().unwrap().snapshot();
            let text: String = frame
                .rows
                .iter()
                .flat_map(|r| r.iter().map(|c| c.grapheme.as_str()))
                .collect::<Vec<_>>()
                .join("");
            // grapheme-per-cell join with newlines approximated by row joins:
            let joined = frame
                .rows
                .iter()
                .map(|r| r.iter().map(|c| c.grapheme.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            if joined.contains("ghostty-pty-ok") {
                found = true;
                break;
            }
            let _ = text;
            std::thread::sleep(Duration::from_millis(50));
        }
        pane.shutdown();
        assert!(found, "echo output never appeared in snapshot");
    }

    #[test]
    fn paste_sanitized() {
        assert_eq!(sanitize_paste("a\r\nb\nc"), "a\rb\rc");
        assert_eq!(sanitize_paste("x\x1b[31mred\x07y\tz"), "x[31mredy\tz");
    }

    #[test]
    fn plain_urls() {
        assert_eq!(plain_url_at("see https://example.com/a,b. end", 6).as_deref(), Some("https://example.com/a,b"));
        assert_eq!(plain_url_at("see www.example.com/x end", 6).as_deref(), Some("https://www.example.com/x"));
        assert_eq!(plain_url_at("no links here", 3), None);
        assert_eq!(plain_url_at("see https://example.com/a,b. end", 0), None);
    }
}

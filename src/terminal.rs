//! Terminal pane: alacritty_terminal does the VT state machine + PTY, we draw the grid.
//!
//! The backend sits behind `TermBackend`-shaped methods (`write`, `resize`, `lock`) so it could
//! be swapped for libghostty-vt later without touching the rendering code much.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;


use alacritty_terminal::event::{Event as TEvent, EventListener, Notify, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TermPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color as AColor, CursorShape, NamedColor, Rgb};
use gpui::{
    AnyElement, App, Bounds, Context, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    KeyDownEvent, Keystroke, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ScrollEvent, SharedString, ShapedLine, Style,
    TextRun, UTF16Selection, Window, actions, div, fill, font, point, prelude::*, px, quad,
    relative, size,
};

use crate::editor::{MAC, primary};
use crate::theme::{Col, Theme, hex, mul_alpha};

actions!(slate_terminal, [TermPaste]);

#[derive(Clone)]
struct Listener {
    tx: flume::Sender<TEvent>,
}

impl EventListener for Listener {
    fn send_event(&self, event: TEvent) {
        let _ = self.tx.send(event);
    }
}

struct Size {
    cols: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct TermPane {
    term: Arc<FairMutex<Term<Listener>>>,
    notifier: Notifier,
    rx: flume::Receiver<TEvent>,
    pub title: String,
    pub exited: bool,
    pub size: (usize, usize),
    cell: (f32, f32),
    selecting: bool,
}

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
            hex(0x8d8a83), hex(0xd9534a), hex(0x4ea366), hex(0xb58300), hex(0x3f84cf), hex(0xa660b8), hex(0x2a9aa1), hex(0xa29f98),
        ]
    }
}

fn idx256(i: u8, dark: bool) -> Col {
    match i {
        0..=15 => ansi16(dark)[i as usize],
        16..=231 => {
            let i = i - 16;
            let l = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            hex(((l(i / 36) as u32) << 16) | ((l((i / 6) % 6) as u32) << 8) | l(i % 6) as u32)
        }
        _ => {
            let g = 8 + (i - 232) * 10;
            hex(((g as u32) << 16) | ((g as u32) << 8) | g as u32)
        }
    }
}

fn rgb(c: Rgb) -> Col {
    hex(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32)
}

impl TermPane {
    pub fn spawn(cwd: &Path) -> Result<TermPane, String> {
        let (tx, rx) = flume::unbounded();
        let listener = Listener { tx };
        let size = Size { cols: 80, lines: 24 };
        let config = Config { scrolling_history: 10_000, ..Default::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "slate".to_string());
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).map(|s| {
            // A login shell, so GUI-launched apps on macOS still get the user's PATH.
            tty::Shell::new(s, vec!["-l".into()])
        });
        let opts = tty::Options { shell, working_directory: Some(cwd.to_path_buf()), drain_on_exit: false, env, ..Default::default() };
        let ws = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 };
        let pty = tty::new(&opts, ws, 0).map_err(|e| format!("couldn't start shell: {e}"))?;
        let ev = EventLoop::new(term.clone(), listener, pty, false, false).map_err(|e| e.to_string())?;
        let notifier = Notifier(ev.channel());
        ev.spawn();
        Ok(TermPane { term, notifier, rx, title: "Terminal".into(), exited: false, size: (80, 24), cell: (8.0, 16.0), selecting: false })
    }

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.notifier.notify(bytes);
    }

    /// Drain pending backend events. Returns true if anything arrived (caller repaints).
    pub fn pump(&mut self, cx: &mut App) -> bool {
        let mut any = false;
        while let Ok(ev) = self.rx.try_recv() {
            any = true;
            match ev {
                TEvent::Title(t) => self.title = t,
                TEvent::ResetTitle => self.title = "Terminal".into(),
                TEvent::PtyWrite(s) => self.write(s.into_bytes()),
                TEvent::ClipboardStore(_, s) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(s)),
                TEvent::Exit | TEvent::ChildExit(_) => self.exited = true,
                TEvent::TextAreaSizeRequest(f) => {
                    let s = f(self.window_size());
                    self.write(s.into_bytes());
                }
                TEvent::ColorRequest(i, f) => {
                    let c = self.term.lock().colors()[i].unwrap_or(Rgb { r: 128, g: 128, b: 128 });
                    self.write(f(c).into_bytes());
                }
                _ => {}
            }
        }
        any
    }

    pub fn has_pending(&self) -> bool {
        !self.rx.is_empty()
    }

    fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.size.1 as u16,
            num_cols: self.size.0 as u16,
            cell_width: self.cell.0 as u16,
            cell_height: self.cell.1 as u16,
        }
    }

    fn resize(&mut self, cols: usize, lines: usize, cell: (f32, f32)) {
        let (cols, lines) = (cols.max(2), lines.max(1));
        if (cols, lines) == self.size {
            self.cell = cell;
            return;
        }
        self.size = (cols, lines);
        self.cell = cell;
        let ws = self.window_size();
        self.notifier.0.send(Msg::Resize(ws)).ok();
        self.term.lock().resize(Size { cols, lines });
    }

    pub fn shutdown(&self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }

    fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let s = text.replace("\r\n", "\r").replace('\n', "\r");
        if bracketed {
            self.write(format!("\x1b[200~{}\x1b[201~", s.replace('\x1b', "")).into_bytes());
        } else {
            self.write(s.into_bytes());
        }
    }

    fn copy_selection(&self, cx: &mut App) -> bool {
        match self.term.lock().selection_to_string() {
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

// ── view entity ─────────────────────────────────────────────────────────────────

pub struct TermView {
    pub pane: TermPane,
    pub focus_handle: FocusHandle,
    last_bounds: Option<Bounds<Pixels>>,
    last_inner: Option<Point<Pixels>>,
    last_cw: f32,
    last_ch: f32,
    last_cursor_rect: Option<Bounds<Pixels>>,
}

impl TermView {
    pub fn new(pane: TermPane, cx: &mut Context<Self>) -> Self {
        TermView { pane, focus_handle: cx.focus_handle(), last_bounds: None, last_inner: None, last_cw: 8.0, last_ch: 16.0, last_cursor_rect: None }
    }

    fn to_point(&self, p: Point<Pixels>, display_offset: usize) -> (TermPoint, Side) {
        let inner = self.last_inner.unwrap_or(self.last_bounds.map(|b| b.origin).unwrap_or(point(px(0.), px(0.))));
        let cw = self.last_cw.max(1.0);
        let ch = self.last_ch.max(1.0);
        let colf = ((f32::from(p.x - inner.x)) / cw).max(0.0);
        let line = ((f32::from(p.y - inner.y)) / ch).floor().max(0.0) as i32;
        let side = if colf.fract() < 0.5 { Side::Left } else { Side::Right };
        let col = (colf.floor() as usize).min(self.pane.size.0.saturating_sub(1));
        let line = line.min(self.pane.size.1 as i32 - 1) - display_offset as i32;
        (TermPoint::new(Line(line), Column(col)), side)
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        let mut term = self.pane.term.lock();
        let off = term.grid().display_offset();
        let (pt, side) = self.to_point(ev.position, off);
        // copy-on-primary-click keeps the selection; a plain click starts a new one
        if ev.click_count >= 3 {
            term.selection = Some(Selection::new(SelectionType::Lines, pt, side));
        } else if ev.click_count == 2 {
            term.selection = Some(Selection::new(SelectionType::Semantic, pt, side));
        } else {
            term.selection = Some(Selection::new(SelectionType::Simple, pt, side));
            self.pane.selecting = true;
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.pane.selecting {
            return;
        }
        let mut term = self.pane.term.lock();
        let off = term.grid().display_offset();
        let (pt, side) = self.to_point(ev.position, off);
        if let Some(s) = term.selection.as_mut() {
            s.update(pt, side);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.pane.selecting = false;
    }

    fn on_scroll_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(self.last_ch));
        let n = (f32::from(d.y) / self.last_ch.max(1.0)).round() as i32;
        if n == 0 {
            return;
        }
        // GPUI: positive delta = wheel down (toward newer output)
        let mut term = self.pane.term.lock();
        let mode = *term.mode();
        if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            let seq: &[u8] = if n > 0 { b"\x1bOB" } else { b"\x1bOA" };
            let mut bytes = vec![];
            for _ in 0..n.unsigned_abs().min(20) {
                bytes.extend_from_slice(seq);
            }
            drop(term);
            self.pane.write(bytes);
        } else {
            term.scroll_display(Scroll::Delta(-n));
        }
        cx.notify();
    }

    /// Returns true when the keystroke was consumed by the terminal.
    fn handle_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let ks = &ev.keystroke;
        // copy with a selection, clear with primary-K (macOS Cmd-K)
        if primary(&ks.modifiers) && !ks.modifiers.control && !ks.modifiers.alt {
            match ks.key.as_str() {
                "c" => {
                    if self.pane.copy_selection(cx) {
                        return true;
                    }
                }
                "k" if MAC => {
                    self.pane.write(&b"\x0c"[..]);
                    self.pane.term.lock().grid_mut().clear_history();
                    cx.notify();
                    return true;
                }
                "v" => return false, // TermPaste action handles it
                _ => {}
            }
        }
        let mode = *self.pane.term.lock().mode();
        match encode_key(ks, mode) {
            Some(bytes) => {
                {
                    let mut t = self.pane.term.lock();
                    t.scroll_display(Scroll::Bottom);
                    t.selection = None;
                }
                self.pane.write(bytes);
                cx.notify();
                true
            }
            None => false,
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
        actual_range.replace(range_utf16);
        Some(String::new())
    }

    fn selected_text_range(&mut self, _ignore: bool, _window: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(&mut self, _range: Option<Range<usize>>, new_text: &str, _window: &mut Window, cx: &mut Context<Self>) {
        if new_text.is_empty() {
            return;
        }
        self.pane.term.lock().scroll_display(Scroll::Bottom);
        self.pane.write(new_text.to_string().into_bytes());
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        _selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range, new_text, window, cx);
    }

    fn bounds_for_range(&mut self, _range: Range<usize>, bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(self.last_cursor_rect.unwrap_or(bounds))
    }

    fn character_index_for_point(&mut self, _point: Point<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        None
    }
}

// ── element ─────────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct TermCtx {
    pub theme: Theme,
    pub font_size: f32,
}

struct TermElement {
    view: Entity<TermView>,
    ctx: TermCtx,
}

struct TermPrepaint {
    quads: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    stroke_quads: Vec<PaintQuad>,
}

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
        let font_size = self.ctx.font_size;
        // cell metrics from the mono font
        let mono = crate::icons::mono_font();
        let mrun = TextRun { len: 1, font: mono.clone(), color: th.text, background_color: None, underline: None, strikethrough: None };
        let mline = window.text_system().shape_line(SharedString::from("M"), px(font_size), &[mrun], None);
        let cw = f32::from(mline.width).max(1.0);
        let ch = (font_size * 1.4).round();
        let pad = 10.0;
        let inner = Bounds::from_corners(
            point(bounds.left() + px(pad), bounds.top() + px(pad)),
            point(bounds.right() - px(pad), bounds.bottom() - px(pad)),
        );
        let cols = (f32::from(inner.right() - inner.left()) / cw).floor() as usize;
        let lines_n = (f32::from(inner.bottom() - inner.top()) / ch).floor() as usize;

        let focused = self.view.read(cx).focus_handle.is_focused(window);
        let (rows_data, cursor_rect, display_off_label, exited) = self.view.update(cx, |v, cx| {
            v.pane.pump(cx);
            v.pane.resize(cols, lines_n, (cw, ch));
            v.last_bounds = Some(bounds);
            v.last_inner = Some(inner.origin);
            v.last_cw = cw;
            v.last_ch = ch;
            let pane = &v.pane;
            let pal16 = ansi16(th.dark);
            let term = pane.term.lock();
            let content = term.renderable_content();
            let colors = content.colors;
            let default_fg = colors[NamedColor::Foreground].map(rgb).unwrap_or(th.text);
            let default_bg = colors[NamedColor::Background].map(rgb).unwrap_or(th.side);
            let resolve = |c: AColor, bold: bool| -> Col {
                match c {
                    AColor::Spec(rgbc) => rgb(rgbc),
                    AColor::Indexed(i) => {
                        let i = if bold && i < 8 { i + 8 } else { i };
                        colors[i as usize].map(rgb).unwrap_or_else(|| idx256(i, th.dark))
                    }
                    AColor::Named(n) => {
                        let n = if bold { n.to_bright() } else { n };
                        let ni = n as usize;
                        colors[ni].map(rgb).unwrap_or_else(|| match n {
                            NamedColor::Foreground | NamedColor::BrightForeground => default_fg,
                            NamedColor::Background => default_bg,
                            NamedColor::DimForeground => mul_alpha(default_fg, 0.66),
                            NamedColor::Cursor => th.cursor,
                            _ if ni < 16 => pal16[ni],
                            _ if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&ni) => {
                                mul_alpha(pal16[ni - NamedColor::DimBlack as usize], 0.66)
                            }
                            _ => default_fg,
                        })
                    }
                }
            };
            let sel = content.selection;
            let display_offset = content.display_offset;
            let cursor = content.cursor;
            let mode = content.mode;
            let mut rows: Vec<Vec<(usize, char, Col, Col, Flags)>> = vec![vec![]; pane.size.1];
            for cell in content.display_iter {
                let row = (cell.point.line.0 + display_offset as i32) as usize;
                if row >= rows.len() {
                    continue;
                }
                let flags = cell.flags;
                if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let bold = flags.contains(Flags::BOLD);
                let mut fg = resolve(cell.fg, bold);
                let mut bg = resolve(cell.bg, false);
                if flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if flags.contains(Flags::DIM) {
                    fg = mul_alpha(fg, 0.66);
                }
                if sel.is_some_and(|s| s.contains(cell.point)) {
                    bg = if th.selection.a < 1.0 { blend(default_bg, th.selection) } else { th.selection };
                }
                rows[row].push((cell.point.column.0, if flags.contains(Flags::HIDDEN) { ' ' } else { cell.c }, fg, bg, flags));
            }
            let cursor_rect = if mode.contains(TermMode::SHOW_CURSOR) && display_offset == 0 {
                let cr = cursor.point.line.0;
                (cr >= 0 && (cr as usize) < pane.size.1).then(|| {
                    (
                        Bounds::new(
                            point(inner.left() + px(cursor.point.column.0 as f32 * cw), inner.top() + px(cr as f32 * ch)),
                            size(px(cw), px(ch)),
                        ),
                        cursor.shape,
                    )
                })
            } else {
                None
            };
            let label = (display_offset > 0).then(|| format!("↑ {display_offset} lines"));
            (rows, cursor_rect, label, pane.exited)
        });

        let mut quads: Vec<PaintQuad> = vec![];
        let mut stroke_quads: Vec<PaintQuad> = vec![];
        let mut draw_lines: Vec<(Point<Pixels>, ShapedLine)> = vec![];
        // background: default_bg carries through cell bgs; paint the pane bg first
        quads.push(fill(bounds, th.side));

        for (r, cells) in rows_data.iter().enumerate() {
            let y = f32::from(inner.top()) + r as f32 * ch;
            for &(c, _, _, bg, flags) in cells {
                if bg != th.side {
                    let w = if flags.contains(Flags::WIDE_CHAR) { 2.0 } else { 1.0 };
                    quads.push(fill(Bounds::new(point(inner.left() + px(c as f32 * cw), px(y)), size(px(cw * w + 0.5), px(ch))), bg));
                }
            }
            let mut i = 0;
            while i < cells.len() {
                let (c0, _, fg, _, fl) = cells[i];
                let italic = fl.contains(Flags::ITALIC);
                let bold = fl.contains(Flags::BOLD);
                let mut text = String::new();
                let mut j = i;
                let mut expect = c0;
                while j < cells.len() {
                    let (c, chr, f2, _, fl2) = cells[j];
                    if (c != expect || f2 != fg || fl2.contains(Flags::ITALIC) != italic || fl2.contains(Flags::BOLD) != bold || fl2.contains(Flags::WIDE_CHAR) || (j > i && cells[j - 1].4.contains(Flags::WIDE_CHAR))) && j > i {
                        break;
                    }
                    text.push(chr);
                    expect = c + if fl2.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
                    j += 1;
                    if fl2.contains(Flags::WIDE_CHAR) {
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
                for k in i..j {
                    let (c, _, f2, _, fl2) = cells[k];
                    if fl2.intersects(Flags::ALL_UNDERLINES) {
                        quads.push(fill(Bounds::new(point(inner.left() + px(c as f32 * cw), px(y + ch - 2.0)), size(px(cw), px(1.0))), f2));
                    }
                    if fl2.contains(Flags::STRIKEOUT) {
                        quads.push(fill(Bounds::new(point(inner.left() + px(c as f32 * cw), px(y + ch / 2.0)), size(px(cw), px(1.0))), f2));
                    }
                }
                i = j.max(i + 1);
            }
        }

        if let Some((cr, shape)) = cursor_rect {
            let c = th.cursor;
            match (shape, focused) {
                (_, false) | (CursorShape::HollowBlock, _) => {
                    stroke_quads.push(quad(cr, px(0.0), gpui::transparent_black(), px(1.0), c, Default::default()));
                }
                (CursorShape::Beam, _) => quads.push(fill(Bounds::new(cr.origin, size(px(2.0), cr.size.height)), c)),
                (CursorShape::Underline, _) => quads.push(fill(Bounds::new(point(cr.left(), cr.bottom() - px(2.0)), size(cr.size.width, px(2.0))), c)),
                (CursorShape::Hidden, _) => {}
                (CursorShape::Block, _) => quads.push(fill(cr, c)),
            }
            self.view.update(cx, |v, _| v.last_cursor_rect = Some(cr));
        }

        if let Some(label) = display_off_label {
            let run = TextRun { len: label.len(), font: font(crate::icons::UI_FAMILY), color: th.dim, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(label), px(11.0), &[run], None);
            let origin = point(bounds.right() - px(10.0) - shaped.width, bounds.top() + px(8.0));
            draw_lines.push((origin, shaped));
        }
        if exited {
            let label = "[process exited]";
            let run = TextRun { len: label.len(), font: font(crate::icons::UI_FAMILY), color: th.dim, background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_line(SharedString::from(label), px(12.0), &[run], None);
            let origin = point(bounds.center().x - shaped.width / 2.0, bounds.bottom() - px(18.0));
            draw_lines.push((origin, shaped));
        }

        TermPrepaint { quads, lines: draw_lines, stroke_quads }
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
        for (origin, line) in &prepaint.lines {
            let _ = line.paint(*origin, px(self.ctx.font_size * 1.4), gpui::TextAlign::Left, None, window, cx);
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

pub fn terminal_element(entity: Entity<TermView>, ctx: TermCtx, _window: &mut Window, _cx: &mut App) -> AnyElement {
    let focus_handle = entity.read(_cx).focus_handle.clone();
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
        .cursor(gpui::CursorStyle::IBeam)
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
    }
    d.into_any_element()
}

fn encode_key(ks: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    if m.platform {
        return None; // app shortcuts (macOS Cmd / Win key)
    }
    let modcode = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let csi = |final_: char| -> Vec<u8> {
        if modcode > 1 {
            format!("\x1b[1;{modcode}{final_}").into_bytes()
        } else if app_cursor && matches!(final_, 'A' | 'B' | 'C' | 'D' | 'H' | 'F') {
            format!("\x1bO{final_}").into_bytes()
        } else {
            format!("\x1b[{final_}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if modcode > 1 { format!("\x1b[{n};{modcode}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() }
    };
    let key = ks.key.as_str();
    Some(match key {
        "enter" => {
            if m.alt { b"\x1b\r".to_vec() } else { b"\r".to_vec() }
        }
        "backspace" => {
            if m.alt { b"\x1b\x7f".to_vec() } else if m.control { b"\x08".to_vec() } else { b"\x7f".to_vec() }
        }
        "tab" => {
            if m.shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() }
        }
        "escape" => b"\x1b".to_vec(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => {
            if MAC && m.alt && !m.shift && modcode == 3 { b"\x1bf".to_vec() } else { csi('C') }
        }
        "left" => {
            if MAC && m.alt && !m.shift && modcode == 3 { b"\x1bb".to_vec() } else { csi('D') }
        }
        "home" => csi('H'),
        "end" => csi('F'),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "delete" => tilde(3),
        "insert" => tilde(2),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        _ if key.chars().count() == 1 => {
            let c = key.chars().next().unwrap();
            if m.control && !m.alt {
                if c.is_ascii_alphabetic() {
                    vec![(c.to_ascii_lowercase() as u8) & 0x1f]
                } else {
                    match c {
                        '[' => vec![0x1b],
                        '\\' => vec![0x1c],
                        ']' => vec![0x1d],
                        ' ' => vec![0x00],
                        '2' => vec![0x00],
                        '6' => vec![0x1e],
                        '-' | '/' => vec![0x1f],
                        _ => return None,
                    }
                }
            } else if m.alt && !MAC {
                // Alt+letter on Linux = Meta (ESC prefix); on macOS Option types via IME.
                if !c.is_ascii_alphabetic() {
                    return None;
                }
                let ch = if m.shift { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
                vec![0x1b, ch as u8]
            } else {
                return None;
            }
        }
        "space" if m.control => vec![0x00],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, m: Modifiers) -> Keystroke {
        Keystroke { modifiers: m, key: key.to_string(), key_char: None }
    }

    #[test]
    fn keys() {
        let n = Modifiers::default();
        assert_eq!(encode_key(&ks("up", n), TermMode::NONE).unwrap(), b"\x1b[A");
        assert_eq!(encode_key(&ks("up", n), TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
        let ctrl = Modifiers { control: true, ..Default::default() };
        assert_eq!(encode_key(&ks("c", ctrl), TermMode::NONE).unwrap(), vec![3]);
        assert_eq!(encode_key(&ks("right", ctrl), TermMode::NONE).unwrap(), b"\x1b[1;5C");
        assert_eq!(encode_key(&ks("pagedown", n), TermMode::NONE).unwrap(), b"\x1b[6~");
        assert!(encode_key(&ks("a", n), TermMode::NONE).is_none());
    }
}

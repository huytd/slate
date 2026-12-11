//! Safe wrapper over libghostty-vt (see `spikes/ghostty-vt/` for the spike
//! that validated this API surface and both link paths).
//!
//! One `GhosttyTerm` owns the C terminal handle plus lazily-created
//! render state, key/mouse encoders, and search. It's not thread-safe by
//! itself (the C API isn't); callers wrap it in a `Mutex` — the PTY parser
//! thread and the UI thread both go through that lock. C callbacks fire
//! synchronously during `vt_write` on the parser thread and only touch
//! the separate `Shared` state, never the terminal lock.
#![allow(dead_code, private_interfaces)]

use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

// ── raw FFI ────────────────────────────────────────────────────────────────

type GResult = c_int;
const OK: GResult = 0;
const OUT_OF_SPACE: GResult = -3;
const NO_VALUE: GResult = -4;

type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyString {
    ptr: *const u8,
    len: usize,
}

#[repr(C)]
struct GhosttyBuffer {
    ptr: *mut u8,
    cap: usize,
    len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyPoint {
    tag: u32,
    _pad0: u32,
    x: u16,
    _pad1: u16,
    y: u32,
    _pad2: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyPointCoordinate {
    x: u16,
    y: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyGridRef {
    node: *mut c_void,
    x: u16,
    y: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttySelection {
    start: GhosttyGridRef,
    end: GhosttyGridRef,
    rectangle: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyStyleColor {
    tag: u8,
    repr: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyStyle {
    fg: GhosttyStyleColor,
    bg: GhosttyStyleColor,
    underline_color: GhosttyStyleColor,
    flags: u16,
    reserved: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyRenderColors {
    size: usize,
    background: [u8; 3],
    foreground: [u8; 3],
    cursor: [u8; 3],
    cursor_has_value: bool,
    palette: [[u8; 3]; 256],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyRenderCursor {
    size: usize,
    viewport_has_value: bool,
    viewport_x: u16,
    viewport_y: u16,
    wide_tail: bool,
    visible: bool,
    blinking: bool,
    password_input: bool,
    visual_style: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyRowSelection {
    size: usize,
    start_x: u16,
    end_x: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GhosttyScrollbar {
    total: u64,
    offset: u64,
    len: u64,
}

#[repr(C)]
struct GhosttyScrollViewport {
    tag: u32,
    // union { delta: i64, row: u64, delta_prompt: i64, _padding: [u64; 2] }
    value: [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyMousePosition {
    x: f32,
    y: f32,
}

#[repr(C)]
struct GhosttyMouseEncoderSize {
    size: usize,
    screen_width: u32,
    screen_height: u32,
    cell_width: u32,
    cell_height: u32,
    padding_top: u32,
    padding_bottom: u32,
    padding_right: u32,
    padding_left: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GhosttyClipboardContent {
    mime: GhosttyString,
    data: GhosttyString,
}

type ClipboardWriteReplyFn = extern "C" fn(*const ClipboardWrite, *const ClipboardWriteReply);
#[repr(C)]
struct ClipboardWrite {
    location: u32,
    _pad: u32,
    contents: *const GhosttyClipboardContent,
    contents_len: usize,
    name: GhosttyString,
    granted: bool,
    can_remember: bool,
    _pad2: [u8; 6],
    ctx: *const c_void,
    reply: Option<ClipboardWriteReplyFn>,
}

#[repr(C)]
struct ClipboardWriteReply {
    size: usize,
    result: u32,
    remember: bool,
}

type ClipboardReadReplyFn = extern "C" fn(*const ClipboardRead, *const ClipboardReadReply);
#[repr(C)]
struct ClipboardRead {
    location: u32,
    _pad: u32,
    mimes: *const GhosttyString,
    mimes_len: usize,
    list: bool,
    _pad2: [u8; 3],
    name: GhosttyString,
    granted: bool,
    can_remember: bool,
    _pad3: [u8; 6],
    ctx: *const c_void,
    reply: Option<ClipboardReadReplyFn>,
}

#[repr(C)]
struct ClipboardReadReply {
    size: usize,
    result: u32,
    _pad: u32,
    contents: *const GhosttyClipboardContent,
    contents_len: usize,
    available: *const GhosttyString,
    available_len: usize,
    remember: bool,
}

type WritePtyFn = extern "C" fn(Handle, *mut c_void, *const u8, usize);
type SimpleCbFn = extern "C" fn(Handle, *mut c_void);
type ClipboardWriteCbFn = extern "C" fn(Handle, *mut c_void, *const ClipboardWrite);
type ClipboardReadCbFn = extern "C" fn(Handle, *mut c_void, *const ClipboardRead);

unsafe extern "C" {
    fn ghostty_terminal_new(alloc: *const c_void, out: *mut Handle, cols: u16, rows: u16) -> GResult;
    fn ghostty_terminal_free(term: Handle);
    fn ghostty_terminal_resize(term: Handle, cols: u16, rows: u16, cw: u32, ch: u32) -> GResult;
    fn ghostty_terminal_vt_write(term: Handle, data: *const u8, len: usize);
    fn ghostty_terminal_set(term: Handle, opt: u32, value: *const c_void) -> GResult;
    fn ghostty_terminal_get(term: Handle, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_terminal_scroll_viewport(term: Handle, behavior: GhosttyScrollViewport) -> GResult;
    fn ghostty_terminal_grid_ref(term: Handle, point: GhosttyPoint, out: *mut GhosttyGridRef) -> GResult;
    fn ghostty_terminal_point_from_grid_ref(
        term: Handle,
        ore: *const GhosttyGridRef,
        tag: u32,
        out: *mut GhosttyPointCoordinate,
    ) -> GResult;
    fn ghostty_grid_ref_cell(ore: *const GhosttyGridRef, out_cell: *mut u64) -> GResult;
    fn ghostty_grid_ref_hyperlink_uri(
        ore: *const GhosttyGridRef,
        buf: *mut u8,
        buf_len: usize,
        out_written: *mut usize,
    ) -> GResult;
    fn ghostty_cell_get(cell: u64, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_render_state_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_render_state_free(state: Handle);
    fn ghostty_render_state_update(state: Handle, term: Handle) -> GResult;
    fn ghostty_render_state_clean(state: Handle) -> GResult;
    fn ghostty_render_state_get(state: Handle, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_render_state_row_iterator_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_render_state_row_iterator_free(it: Handle);
    fn ghostty_render_state_row_iterator_next(it: Handle, y: *mut u16) -> bool;
    fn ghostty_render_state_row_get(it: Handle, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_render_state_row_cells_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_render_state_row_cells_free(cells: Handle);
    fn ghostty_render_state_row_cells_next(cells: Handle) -> bool;
    fn ghostty_render_state_row_cells_get(cells: Handle, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_key_encoder_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_key_encoder_free(enc: Handle);
    fn ghostty_key_encoder_set(enc: Handle, opt: u32, value: *const c_void) -> GResult;
    fn ghostty_key_encoder_set_from_terminal(enc: Handle, term: Handle) -> GResult;
    fn ghostty_key_encoder_encode(enc: Handle, ev: Handle, buf: *mut u8, cap: usize, written: *mut usize) -> GResult;
    fn ghostty_key_event_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_key_event_free(ev: Handle);
    fn ghostty_key_event_set_action(ev: Handle, action: u32) -> GResult;
    fn ghostty_key_event_set_key(ev: Handle, key: u32) -> GResult;
    fn ghostty_key_event_set_mods(ev: Handle, mods: u32) -> GResult;
    fn ghostty_key_event_set_composing(ev: Handle, composing: bool) -> GResult;
    fn ghostty_key_event_set_utf8(ev: Handle, utf8: GhosttyString) -> GResult;
    fn ghostty_key_event_set_unshifted_codepoint(ev: Handle, cp: u32) -> GResult;
    fn ghostty_mouse_encoder_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_mouse_encoder_free(enc: Handle);
    fn ghostty_mouse_encoder_set(enc: Handle, opt: u32, value: *const c_void) -> GResult;
    fn ghostty_mouse_encoder_set_from_terminal(enc: Handle, term: Handle) -> GResult;
    fn ghostty_mouse_encoder_encode(enc: Handle, ev: Handle, buf: *mut u8, cap: usize, written: *mut usize) -> GResult;
    fn ghostty_mouse_event_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_mouse_event_free(ev: Handle);
    fn ghostty_mouse_event_set_action(ev: Handle, action: u32) -> GResult;
    fn ghostty_mouse_event_set_button(ev: Handle, button: u32) -> GResult;
    fn ghostty_mouse_event_set_mods(ev: Handle, mods: u32) -> GResult;
    fn ghostty_mouse_event_set_position(ev: Handle, pos: GhosttyMousePosition) -> GResult;
    fn ghostty_search_new(alloc: *const c_void, out: *mut Handle, term: Handle) -> GResult;
    fn ghostty_search_free(search: Handle);
    fn ghostty_search_set(search: Handle, opt: u32, value: *const c_void) -> GResult;
    fn ghostty_search_get(search: Handle, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_search_run(search: Handle) -> GResult;
    fn ghostty_search_feed(search: Handle) -> GResult;
    fn ghostty_search_select_next(search: Handle) -> GResult;
    fn ghostty_search_select_prev(search: Handle) -> GResult;
    fn ghostty_render_state_image_iterator_new(alloc: *const c_void, out: *mut Handle) -> GResult;
    fn ghostty_render_state_image_iterator_free(it: Handle);
    fn ghostty_render_state_image_iterator_next(it: Handle) -> bool;
    fn ghostty_render_state_image_get(it: Handle, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_kitty_graphics_image(graphics: Handle, image_id: u32) -> Handle;
    fn ghostty_kitty_graphics_image_get(image: Handle, data: u32, out: *mut c_void) -> GResult;
    fn ghostty_kitty_graphics_animation_tick(graphics: Handle, now_ms: u64, next_ms: *mut u64) -> GResult;
    fn ghostty_paste_encode(data: *const u8, len: usize, bracketed: bool, buf: *mut u8, cap: usize, written: *mut usize) -> GResult;
    fn ghostty_formatter_terminal_new(alloc: *const c_void, out: *mut Handle, term: Handle) -> GResult;
    fn ghostty_formatter_free(fmt: Handle);
    fn ghostty_formatter_set(fmt: Handle, opt: u32, value: *const c_void) -> GResult;
    fn ghostty_formatter_format_alloc(fmt: Handle, alloc: *const c_void, out: *mut *mut u8, len: *mut usize) -> GResult;
    fn ghostty_free(alloc: *const c_void, ptr: *mut u8, len: usize);
}

// Option / data ids (ghostty/vt/terminal.h)
const OPT_USERDATA: u32 = 1;
const OPT_WRITE_PTY: u32 = 2;
const OPT_BELL: u32 = 3;
const OPT_TITLE_CHANGED: u32 = 6;
const OPT_SELECTION: u32 = 22;
const OPT_PWD_CHANGED: u32 = 26;
const OPT_CLIPBOARD_WRITE: u32 = 27;
const OPT_SCROLLBACK_MAX_LINES: u32 = 29;
const OPT_CLIPBOARD_READ: u32 = 39;

const DATA_ACTIVE_SCREEN: u32 = 6;
const DATA_SCROLLBAR: u32 = 9;
const DATA_MOUSE_TRACKING: u32 = 11;
const DATA_TITLE: u32 = 12;
const DATA_PWD: u32 = 13;
const DATA_TOTAL_ROWS: u32 = 14;
const DATA_MODE: u32 = 37;

const RENDER_DATA_ROW_ITERATOR: u32 = 4;
const RENDER_DATA_CURSOR: u32 = 18;
const RENDER_DATA_COLORS: u32 = 19;
const ROW_DATA_CELLS: u32 = 3;
const ROW_DATA_SELECTION: u32 = 4;
const ROW_CELLS_STYLE: u32 = 2;
const ROW_CELLS_GRAPHEMES_UTF8: u32 = 9;
const ROW_CELLS_RAW: u32 = 1;

const CELL_CODEPOINT: u32 = 1;
const CELL_WIDE: u32 = 3;
const CELL_HAS_HYPERLINK: u32 = 7;
const CELL_SEMANTIC: u32 = 9;

const POINT_ACTIVE: u32 = 0;
const POINT_VIEWPORT: u32 = 1;
const POINT_SCREEN: u32 = 2;

// ── shared callback state ──────────────────────────────────────────────────

#[derive(Default)]
struct SharedState {
    writer_tx: Option<flume::Sender<Vec<u8>>>,
    title: Option<String>,
    pwd: Option<PathBuf>,
    bell: bool,
    exited: bool,
    clipboard_writes: VecDeque<String>,
    clipboard_cache: String,
}

pub struct Shared {
    state: Mutex<SharedState>,
}

impl Shared {
    pub fn new() -> Arc<Shared> {
        Arc::new(Shared { state: Mutex::new(SharedState::default()) })
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.state.lock().unwrap()
    }
    pub fn set_writer(&self, tx: flume::Sender<Vec<u8>>) {
        self.lock().writer_tx = Some(tx);
    }
    /// Drain pending callback events: (title, pwd, bell, clipboard writes)
    pub fn drain(&self) -> (Option<String>, Option<PathBuf>, bool, Vec<String>) {
        let mut s = self.lock();
        (
            s.title.take(),
            s.pwd.take(),
            std::mem::replace(&mut s.bell, false),
            s.clipboard_writes.drain(..).collect(),
        )
    }
    pub fn set_clipboard_cache(&self, text: String) {
        self.lock().clipboard_cache = text;
    }
    pub fn set_exited(&self) {
        self.lock().exited = true;
    }
    pub fn take_exited(&self) -> bool {
        std::mem::replace(&mut self.lock().exited, false)
    }
}

fn shared_from(ud: *mut c_void) -> Arc<Shared> {
    // userdata is an Arc<Shared> leaked via into_raw at terminal creation.
    // SAFETY: pointer stays valid until GhosttyTerm::drop reclaims it.
    let ptr = ud as *const Shared;
    // Clone without consuming the leaked reference: bump via from_raw +
    // forget a clone.
    let arc = unsafe { Arc::from_raw(ptr) };
    let cloned = arc.clone();
    std::mem::forget(arc);
    cloned
}

fn gstring_read(gs: &GhosttyString) -> Vec<u8> {
    if gs.ptr.is_null() || gs.len == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(gs.ptr, gs.len).to_vec() }
}

fn term_get_string(term: Handle, data: u32) -> String {
    let mut gs = GhosttyString { ptr: std::ptr::null(), len: 0 };
    let r = unsafe { ghostty_terminal_get(term, data, &mut gs as *mut _ as *mut c_void) };
    if r != OK {
        return String::new();
    }
    String::from_utf8_lossy(&gstring_read(&gs)).to_string()
}

extern "C" fn cb_write_pty(_term: Handle, ud: *mut c_void, data: *const u8, len: usize) {
    if ud.is_null() || data.is_null() || len == 0 {
        return;
    }
    let shared = shared_from(ud);
    let bytes = unsafe { std::slice::from_raw_parts(data, len) }.to_vec();
    if let Some(tx) = &shared.lock().writer_tx {
        let _ = tx.send(bytes);
    }
}

extern "C" fn cb_bell(_term: Handle, ud: *mut c_void) {
    if !ud.is_null() {
        shared_from(ud).lock().bell = true;
    }
}

extern "C" fn cb_title_changed(term: Handle, ud: *mut c_void) {
    if !ud.is_null() {
        let t = term_get_string(term, DATA_TITLE);
        shared_from(ud).lock().title = Some(t);
    }
}

extern "C" fn cb_pwd_changed(term: Handle, ud: *mut c_void) {
    if !ud.is_null() {
        let p = term_get_string(term, DATA_PWD);
        if !p.is_empty() {
            shared_from(ud).lock().pwd = Some(PathBuf::from(p));
        }
    }
}

extern "C" fn cb_clipboard_write(_term: Handle, ud: *mut c_void, write: *const ClipboardWrite) {
    if ud.is_null() || write.is_null() {
        return;
    }
    let shared = shared_from(ud);
    let w = unsafe { &*write };
    let mut text = String::new();
    if w.contents_len > 0 && !w.contents.is_null() {
        let contents = unsafe { std::slice::from_raw_parts(w.contents, w.contents_len) };
        // Prefer text/plain, fall back to the first entry.
        let pick = contents
            .iter()
            .find(|c| gstring_read(&c.mime) == b"text/plain")
            .unwrap_or(&contents[0]);
        text = String::from_utf8_lossy(&gstring_read(&pick.data)).to_string();
    }
    shared.lock().clipboard_writes.push_back(text);
    if let Some(reply) = w.reply {
        let r = ClipboardWriteReply { size: std::mem::size_of::<ClipboardWriteReply>(), result: 0, remember: false };
        reply(w, &r);
    }
}

extern "C" fn cb_clipboard_read(_term: Handle, ud: *mut c_void, read: *const ClipboardRead) {
    if ud.is_null() || read.is_null() {
        return;
    }
    let shared = shared_from(ud);
    let cache = shared.lock().clipboard_cache.clone();
    let r = unsafe { &*read };
    if let Some(reply) = r.reply {
        if cache.is_empty() {
            // result UNSUPPORTED (2): the app gets no clipboard content.
            let rep = ClipboardReadReply {
                size: std::mem::size_of::<ClipboardReadReply>(),
                result: 2,
                _pad: 0,
                contents: std::ptr::null(),
                contents_len: 0,
                available: std::ptr::null(),
                available_len: 0,
                remember: false,
            };
            reply(r, &rep);
        } else {
            let mime = GhosttyString { ptr: b"text/plain".as_ptr(), len: 10 };
            let content = GhosttyClipboardContent {
                mime,
                data: GhosttyString { ptr: cache.as_ptr(), len: cache.len() },
            };
            let rep = ClipboardReadReply {
                size: std::mem::size_of::<ClipboardReadReply>(),
                result: 0,
                _pad: 0,
                contents: &content,
                contents_len: 1,
                available: std::ptr::null(),
                available_len: 0,
                remember: false,
            };
            reply(r, &rep);
        }
    }
}

// ── frame snapshot ─────────────────────────────────────────────────────────

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CursorShape {
    Bar,
    Block,
    Underline,
    HollowBlock,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellAttrs {
    pub bold: bool,
    pub italic: bool,
    pub dim: bool,
    pub inverse: bool,
    pub hidden: bool,
    pub strike: bool,
    /// SGR underline kind: 0 none, 1 single, 2 double, 3 curly, 4 dotted, 5 dashed.
    pub underline: u8,
}

pub struct FrameCell {
    pub col: u16,
    pub grapheme: String,
    pub width: u16,
    pub fg: Rgb,
    pub bg: Rgb,
    /// Palette index when the style color was indexed (unbrightened);
    /// frontends may re-theme indices 0..16.
    pub fg_pal: Option<u8>,
    pub bg_pal: Option<u8>,
    /// Style color was unset (tag NONE): use the frame default color.
    pub fg_is_default: bool,
    pub bg_is_default: bool,
    pub attrs: CellAttrs,
    pub ul_color: Option<Rgb>,
    pub hyperlink: bool,
    pub selected: bool,
}

pub struct ImagePlacement {
    pub image_id: u32,
    pub generation: u64,
    pub col: i32,
    pub row: i32,
    pub cols: u16,
    pub rows: u16,
    pub cell_offset_x: i32,
    pub cell_offset_y: i32,
    pub pixel_w: u32,
    pub pixel_h: u32,
    pub z: i32,
    /// 0 = below background, 1 = below text, 2 = above text.
    pub layer: u32,
}

pub struct Frame {
    pub rows: Vec<Vec<FrameCell>>,
    pub images: Vec<ImagePlacement>,
    pub cursor: Option<(u16, u16, CursorShape, bool)>, // x, y, shape, blinking
    pub default_fg: Rgb,
    pub default_bg: Rgb,
    /// Factory defaults (before OSC 10/11 changes), for theme overrides.
    pub factory_fg: Rgb,
    pub factory_bg: Rgb,
    pub cursor_color: Option<Rgb>,
    pub palette: [[u8; 3]; 256],
    /// (total_rows, offset, visible_len) in SCREEN row space.
    pub scrollbar: (u64, u64, u64),
    pub alt_screen: bool,
    pub mouse_tracking: u32,
    pub bracketed_paste: bool,
    pub focus_reporting: bool,
}

fn resolve_color(c: &GhosttyStyleColor, palette: &[[u8; 3]; 256], default: Rgb, bold: bool) -> Rgb {
    match c.tag {
        1 => {
            // PALETTE (value byte 0)
            let mut idx = c.repr[0] as usize;
            if bold && idx < 8 {
                idx += 8;
            }
            palette[idx]
        }
        2 => [c.repr[0], c.repr[1], c.repr[2]],
        _ => default,
    }
}

// ── terminal ───────────────────────────────────────────────────────────────

pub struct GhosttyTerm {
    handle: Handle,
    shared_raw: *mut c_void,
    render_state: Handle,
    row_iter: Handle,
    row_cells: Handle,
    key_encoder: Handle,
    mouse_encoder: Handle,
    search: Handle,
    image_iter: Handle,
    mouse_size: Option<(u32, u32, u32, u32)>, // screen_w, screen_h, cell_w, cell_h (px)
}

// SAFETY: the handle is only ever touched through &mut self under the
// caller's Mutex (see terminal.rs). Callbacks only touch Shared.
unsafe impl Send for GhosttyTerm {}

fn check(r: GResult, what: &str) -> Result<(), String> {
    if r == OK {
        Ok(())
    } else {
        Err(format!("ghostty {what} failed: {r}"))
    }
}

impl GhosttyTerm {
    pub fn new(cols: u16, rows: u16, shared: &Arc<Shared>) -> Result<GhosttyTerm, String> {
        let mut handle: Handle = std::ptr::null_mut();
        check(unsafe { ghostty_terminal_new(std::ptr::null(), &mut handle, cols.max(1), rows.max(1)) }, "terminal_new")?;
        let shared_raw = Arc::into_raw(shared.clone()) as *mut c_void;
        let t = GhosttyTerm {
            handle,
            shared_raw,
            render_state: std::ptr::null_mut(),
            row_iter: std::ptr::null_mut(),
            row_cells: std::ptr::null_mut(),
            key_encoder: std::ptr::null_mut(),
            mouse_encoder: std::ptr::null_mut(),
            search: std::ptr::null_mut(),
            image_iter: std::ptr::null_mut(),
            mouse_size: None,
        };
        // Register callbacks. Values are pointers to the values.
        let set = |opt: u32, v: *const c_void| -> Result<(), String> {
            check(unsafe { ghostty_terminal_set(t.handle, opt, v) }, "terminal_set")?;
            Ok(())
        };
        // NB: callback options take the function pointer *by value* cast to
        // void* (see upstream c-vt-effects example), while userdata is the
        // pointer value itself.
        set(OPT_USERDATA, shared_raw as *const c_void)?;
        let wp: WritePtyFn = cb_write_pty;
        set(OPT_WRITE_PTY, wp as *const c_void)?;
        let bell: SimpleCbFn = cb_bell;
        set(OPT_BELL, bell as *const c_void)?;
        let tc: SimpleCbFn = cb_title_changed;
        set(OPT_TITLE_CHANGED, tc as *const c_void)?;
        let pc: SimpleCbFn = cb_pwd_changed;
        set(OPT_PWD_CHANGED, pc as *const c_void)?;
        let cw: ClipboardWriteCbFn = cb_clipboard_write;
        set(OPT_CLIPBOARD_WRITE, cw as *const c_void)?;
        let cr: ClipboardReadCbFn = cb_clipboard_read;
        set(OPT_CLIPBOARD_READ, cr as *const c_void)?;
        let max_lines: u64 = 10_000;
        set(OPT_SCROLLBACK_MAX_LINES, &max_lines as *const u64 as *const c_void)?;
        // Kitty graphics are disabled until a storage limit is set.
        let storage_limit: u64 = 128 * 1024 * 1024;
        set(16, &storage_limit as *const u64 as *const c_void)?;
        Ok(t)
    }

    pub fn vt_write(&mut self, data: &[u8]) {
        if !data.is_empty() {
            unsafe { ghostty_terminal_vt_write(self.handle, data.as_ptr(), data.len()) };
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w_px: u32, cell_h_px: u32) {
        let _ = unsafe { ghostty_terminal_resize(self.handle, cols.max(1), rows.max(1), cell_w_px.max(1), cell_h_px.max(1)) };
    }

    fn get<T: Default>(&self, data: u32) -> Option<T> {
        let mut v = T::default();
        let r = unsafe { ghostty_terminal_get(self.handle, data, &mut v as *mut T as *mut c_void) };
        (r == OK).then_some(v)
    }

    pub fn alt_screen(&self) -> bool {
        self.get::<u32>(DATA_ACTIVE_SCREEN).unwrap_or(0) == 1
    }

    pub fn mouse_tracking(&self) -> u32 {
        self.get::<u32>(DATA_MOUSE_TRACKING).unwrap_or(0)
    }

    pub fn total_rows(&self) -> u64 {
        self.get::<u64>(DATA_TOTAL_ROWS).unwrap_or(0)
    }

    pub fn scrollbar(&self) -> (u64, u64, u64) {
        match self.get::<GhosttyScrollbar>(DATA_SCROLLBAR) {
            Some(s) => (s.total, s.offset, s.len),
            None => (0, 0, 0),
        }
    }

    pub fn mode_enabled(&self, num: u16, ansi: bool) -> bool {
        #[repr(C)]
        struct ModeConfig {
            mode: u16,
            value: bool,
        }
        let mut cfg = ModeConfig { mode: (num & 0x7FFF) | ((ansi as u16) << 15), value: false };
        let r = unsafe { ghostty_terminal_get(self.handle, DATA_MODE, &mut cfg as *mut _ as *mut c_void) };
        r == OK && cfg.value
    }

    pub fn bracketed_paste(&self) -> bool {
        self.mode_enabled(2004, false)
    }

    pub fn kitty_flags(&self) -> u8 {
        self.get::<u8>(8).unwrap_or(0)
    }

    pub fn focus_reporting(&self) -> bool {
        self.mode_enabled(1004, false)
    }

    pub fn scroll_delta(&mut self, delta: i64) {
        let b = GhosttyScrollViewport { tag: 2, value: [delta as u64, 0] };
        let _ = unsafe { ghostty_terminal_scroll_viewport(self.handle, b) };
    }

    pub fn scroll_row(&mut self, row: u64) {
        let b = GhosttyScrollViewport { tag: 3, value: [row, 0] };
        let _ = unsafe { ghostty_terminal_scroll_viewport(self.handle, b) };
    }

    pub fn scroll_bottom(&mut self) {
        let b = GhosttyScrollViewport { tag: 1, value: [0, 0] };
        let _ = unsafe { ghostty_terminal_scroll_viewport(self.handle, b) };
    }

    pub fn grid_ref(&self, tag: u32, x: u16, y: u32) -> Option<GhosttyGridRef> {
        let point = GhosttyPoint { tag, _pad0: 0, x, _pad1: 0, y, _pad2: 0 };
        let mut ore = GhosttyGridRef { node: std::ptr::null_mut(), x: 0, y: 0 };
        let r = unsafe { ghostty_terminal_grid_ref(self.handle, point, &mut ore) };
        (r == OK && !ore.node.is_null()).then_some(ore)
    }

    pub fn point_from_grid_ref(&self, ore: &GhosttyGridRef, tag: u32) -> Option<(u16, u32)> {
        let mut out = GhosttyPointCoordinate { x: 0, y: 0 };
        let r = unsafe { ghostty_terminal_point_from_grid_ref(self.handle, ore, tag, &mut out) };
        (r == OK).then_some((out.x, out.y))
    }

    fn cell_at(&self, ore: &GhosttyGridRef) -> Option<u64> {
        let mut cell: u64 = 0;
        let r = unsafe { ghostty_grid_ref_cell(ore, &mut cell) };
        (r == OK).then_some(cell)
    }

    fn cell_data<T: Default>(&self, cell: u64, what: u32) -> Option<T> {
        let mut v = T::default();
        let r = unsafe { ghostty_cell_get(cell, what, &mut v as *mut T as *mut c_void) };
        (r == OK).then_some(v)
    }

    /// Hyperlink URI at a viewport cell, if any (OSC 8 only).
    pub fn hyperlink_uri_at(&self, x: u16, y: u16) -> Option<String> {
        let ore = self.grid_ref(POINT_VIEWPORT, x, y as u32)?;
        let cell = self.cell_at(&ore)?;
        if !self.cell_data::<bool>(cell, CELL_HAS_HYPERLINK).unwrap_or(false) {
            return None;
        }
        let mut buf = vec![0u8; 1024];
        let mut written: usize = 0;
        let r = unsafe { ghostty_grid_ref_hyperlink_uri(&ore, buf.as_mut_ptr(), buf.len(), &mut written) };
        if r != OK {
            return None;
        }
        buf.truncate(written.min(buf.len()));
        Some(String::from_utf8_lossy(&buf).to_string())
    }

    /// Text of one SCREEN-tagged row (0 = top of scrollback), first
    /// codepoint per cell. Used by vi motions.
    pub fn line_text_screen(&self, row: u32, cols: u16) -> String {
        let mut s = String::new();
        for x in 0..cols {
            let Some(ore) = self.grid_ref(POINT_SCREEN, x, row) else { continue };
            let Some(cell) = self.cell_at(&ore) else { continue };
            let cp: u32 = self.cell_data(cell, CELL_CODEPOINT).unwrap_or(0);
            s.push(if cp == 0 { ' ' } else { char::from_u32(cp).unwrap_or('\u{fffd}') });
        }
        s
    }

    /// OSC 133 semantic content of a cell (0 output, 1 input, 2 prompt).
    pub fn cell_semantic(&self, screen_row: u32, col: u16) -> u32 {
        let Some(ore) = self.grid_ref(POINT_SCREEN, col, screen_row) else { return 0 };
        let Some(cell) = self.cell_at(&ore) else { return 0 };
        self.cell_data(cell, CELL_SEMANTIC).unwrap_or(0)
    }

    /// Set (or clear, with None) the terminal selection from two
    /// SCREEN-tagged points. src/dst order preserved.
    pub fn set_selection(&mut self, sel: Option<((u16, u32), (u16, u32), bool)>) {
        match sel {
            None => {
                let _ = unsafe { ghostty_terminal_set(self.handle, OPT_SELECTION, std::ptr::null()) };
            }
            Some(((sx, sy), (ex, ey), rectangle)) => {
                let (Some(start), Some(end)) = (self.grid_ref(POINT_SCREEN, sx, sy), self.grid_ref(POINT_SCREEN, ex, ey)) else {
                    return;
                };
                let sel = GhosttySelection { start, end, rectangle };
                let _ = unsafe { ghostty_terminal_set(self.handle, OPT_SELECTION, &sel as *const _ as *const c_void) };
            }
        }
    }

    pub fn clear_selection(&mut self) {
        self.set_selection(None);
    }

    /// Copy the current selection to plain text via the formatter.
    pub fn selection_to_string(&mut self) -> Option<String> {
        let mut fmt: Handle = std::ptr::null_mut();
        if unsafe { ghostty_formatter_terminal_new(std::ptr::null(), &mut fmt, self.handle) } != OK {
            return None;
        }
        let out = (|| {
            let mut selection = GhosttySelection {
                start: GhosttyGridRef { node: std::ptr::null_mut(), x: 0, y: 0 },
                end: GhosttyGridRef { node: std::ptr::null_mut(), x: 0, y: 0 },
                rectangle: false,
            };
            // OPT_SELECTION formatter input expects a GhosttySelection*.
            let r = unsafe { ghostty_terminal_get(self.handle, 31, &mut selection as *mut _ as *mut c_void) };
            if r != OK || selection.start.node.is_null() {
                return None;
            }
            let unwrap: bool = true;
            let trim: bool = true;
            let _ = unsafe { ghostty_formatter_set(fmt, 2, &unwrap as *const bool as *const c_void) };
            let _ = unsafe { ghostty_formatter_set(fmt, 3, &trim as *const bool as *const c_void) };
            let _ = unsafe { ghostty_formatter_set(fmt, 4, &selection as *const _ as *const c_void) };
            let mut buf: *mut u8 = std::ptr::null_mut();
            let mut len: usize = 0;
            if unsafe { ghostty_formatter_format_alloc(fmt, std::ptr::null(), &mut buf, &mut len) } != OK || buf.is_null() {
                return None;
            }
            let bytes = unsafe { std::slice::from_raw_parts(buf, len) }.to_vec();
            unsafe { ghostty_free(std::ptr::null(), buf, len) };
            // Formatter plain output ends without necessarily trimming the
            // final newline added between lines; strip exactly one trailing
            // newline if present, keep internal structure.
            let mut s = String::from_utf8_lossy(&bytes).to_string();
            if s.ends_with('\n') {
                s.pop();
            }
            Some(s)
        })();
        unsafe { ghostty_formatter_free(fmt) };
        out
    }

    fn kitty_graphics(&self) -> Option<Handle> {
        self.get::<Handle>(30).filter(|h| !h.is_null())
    }

    /// Decoded pixels for a kitty image: (width, height, bytes, format)
    /// where format 0=RGB, 1=RGBA, 2=PNG (already decoded to RGBA by the lib).
    pub fn image_pixels(&mut self, image_id: u32) -> Option<(u32, u32, Vec<u8>, u32)> {
        let kitty = self.kitty_graphics()?;
        let img = unsafe { ghostty_kitty_graphics_image(kitty, image_id) };
        if img.is_null() {
            return None;
        }
        let iget = |data: u32| -> u32 {
            let mut v: u32 = 0;
            let _ = unsafe { ghostty_kitty_graphics_image_get(img, data, &mut v as *mut _ as *mut c_void) };
            v
        };
        let (w, h, format) = (iget(3), iget(4), iget(5));
        let mut gs = GhosttyString { ptr: std::ptr::null(), len: 0 };
        if unsafe { ghostty_kitty_graphics_image_get(img, 7, &mut gs as *mut _ as *mut c_void) } != OK {
            return None;
        }
        Some((w, h, gstring_read(&gs), format))
    }

    // ── snapshot ───────────────────────────────────────────────────────────

    pub fn snapshot(&mut self) -> Frame {
        if self.render_state.is_null() {
            let _ = unsafe { ghostty_render_state_new(std::ptr::null(), &mut self.render_state) };
        }
        if self.row_iter.is_null() {
            let _ = unsafe { ghostty_render_state_row_iterator_new(std::ptr::null(), &mut self.row_iter) };
        }
        if self.row_cells.is_null() {
            let _ = unsafe { ghostty_render_state_row_cells_new(std::ptr::null(), &mut self.row_cells) };
        }
        let _ = unsafe { ghostty_render_state_update(self.render_state, self.handle) };

        let mut colors = GhosttyRenderColors {
            size: std::mem::size_of::<GhosttyRenderColors>(),
            background: [0, 0, 0],
            foreground: [255, 255, 255],
            cursor: [0, 0, 0],
            cursor_has_value: false,
            palette: [[0, 0, 0]; 256],
        };
        let _ = unsafe { ghostty_render_state_get(self.render_state, RENDER_DATA_COLORS, &mut colors as *mut _ as *mut c_void) };
        let mut cursor_s = GhosttyRenderCursor {
            size: std::mem::size_of::<GhosttyRenderCursor>(),
            viewport_has_value: false,
            viewport_x: 0,
            viewport_y: 0,
            wide_tail: false,
            visible: false,
            blinking: false,
            password_input: false,
            visual_style: 1,
        };
        let _ = unsafe { ghostty_render_state_get(self.render_state, RENDER_DATA_CURSOR, &mut cursor_s as *mut _ as *mut c_void) };
        let cursor = if cursor_s.visible && cursor_s.viewport_has_value {
            let shape = match cursor_s.visual_style {
                0 => CursorShape::Bar,
                2 => CursorShape::Underline,
                3 => CursorShape::HollowBlock,
                _ => CursorShape::Block,
            };
            Some((cursor_s.viewport_x, cursor_s.viewport_y, shape, cursor_s.blinking))
        } else {
            None
        };

        let _ = unsafe { ghostty_render_state_get(self.render_state, RENDER_DATA_ROW_ITERATOR, &mut self.row_iter as *mut _ as *mut c_void) };
        let mut rows: Vec<Vec<FrameCell>> = Vec::new();
        let mut y: u16 = 0;
        let mut buf = vec![0u8; 64];
        while unsafe { ghostty_render_state_row_iterator_next(self.row_iter, &mut y) } {
            // Row selection range (inclusive cols), NO_VALUE if none.
            let mut rsel = GhosttyRowSelection { size: std::mem::size_of::<GhosttyRowSelection>(), start_x: 0, end_x: 0 };
            let rsel_r = unsafe { ghostty_render_state_row_get(self.row_iter, ROW_DATA_SELECTION, &mut rsel as *mut _ as *mut c_void) };
            let sel_range = (rsel_r == OK).then_some((rsel.start_x, rsel.end_x));
            let _ = unsafe { ghostty_render_state_row_get(self.row_iter, ROW_DATA_CELLS, &mut self.row_cells as *mut _ as *mut c_void) };
            let mut cells: Vec<FrameCell> = Vec::new();
            let mut col: u16 = 0;
            loop {
                if !unsafe { ghostty_render_state_row_cells_next(self.row_cells) } {
                    break;
                }
                let mut style = GhosttyStyle {
                    fg: GhosttyStyleColor { tag: 0, repr: [0; 3] },
                    bg: GhosttyStyleColor { tag: 0, repr: [0; 3] },
                    underline_color: GhosttyStyleColor { tag: 0, repr: [0; 3] },
                    flags: 0,
                    reserved: 0,
                };
                let _ = unsafe { ghostty_render_state_row_cells_get(self.row_cells, ROW_CELLS_STYLE, &mut style as *mut _ as *mut c_void) };
                let mut raw: u64 = 0;
                let _ = unsafe { ghostty_render_state_row_cells_get(self.row_cells, ROW_CELLS_RAW, &mut raw as *mut _ as *mut c_void) };
                // Grapheme UTF-8 with grow-on-demand.
                let grapheme = loop {
                    let mut gb = GhosttyBuffer { ptr: buf.as_mut_ptr(), cap: buf.len(), len: 0 };
                    let r = unsafe { ghostty_render_state_row_cells_get(self.row_cells, ROW_CELLS_GRAPHEMES_UTF8, &mut gb as *mut _ as *mut c_void) };
                    if r == OUT_OF_SPACE {
                        let need = gb.len.max(buf.len() * 2);
                        if need > 8192 {
                            break String::new();
                        }
                        buf.resize(need, 0);
                        continue;
                    }
                    if r != OK {
                        break String::new();
                    }
                    break String::from_utf8_lossy(&buf[..gb.len.min(buf.len())]).to_string();
                };
                let bold = style.flags & 1 != 0;
                let mut fg = resolve_color(&style.fg, &colors.palette, colors.foreground, bold);
                let mut bg = resolve_color(&style.bg, &colors.palette, colors.background, false);
                let attrs = CellAttrs {
                    bold,
                    italic: style.flags & 2 != 0,
                    dim: style.flags & 4 != 0,
                    inverse: style.flags & 16 != 0,
                    hidden: style.flags & 32 != 0,
                    strike: style.flags & 64 != 0,
                    underline: ((style.flags >> 8) & 0x7) as u8,
                };
                let (mut fg_pal, mut bg_pal) = (
                    (style.fg.tag == 1).then_some(style.fg.repr[0]),
                    (style.bg.tag == 1).then_some(style.bg.repr[0]),
                );
                let (mut fg_is_default, mut bg_is_default) = (style.fg.tag == 0, style.bg.tag == 0);
                if attrs.inverse {
                    std::mem::swap(&mut fg, &mut bg);
                    std::mem::swap(&mut fg_pal, &mut bg_pal);
                    std::mem::swap(&mut fg_is_default, &mut bg_is_default);
                }
                let hyperlink = self.cell_data::<bool>(raw, CELL_HAS_HYPERLINK).unwrap_or(false);
                let ul_color = if style.underline_color.tag != 0 {
                    Some(resolve_color(&style.underline_color, &colors.palette, fg, false))
                } else {
                    None
                };
                // Width from the lib's own wide classification, NOT
                // unicode-width: the two disagree for some glyphs, and
                // column accounting must match the grid exactly or every
                // following cell on the row shifts.
                let wide_kind: u32 = self.cell_data(raw, CELL_WIDE).unwrap_or(0);
                if wide_kind >= 2 {
                    // Spacer tail/head: occupies a grid column but renders
                    // nothing. Skip it; col still advances by one below.
                    col += 1;
                    continue;
                }
                let width = if wide_kind == 1 { 2 } else { 1 };
                let selected = sel_range.is_some_and(|(a, b)| col >= a && col <= b);
                cells.push(FrameCell {
                    col,
                    grapheme,
                    width,
                    fg,
                    bg,
                    fg_pal,
                    bg_pal,
                    fg_is_default,
                    bg_is_default,
                    attrs,
                    ul_color,
                    hyperlink,
                    selected,
                });
                col += 1;
            }
            rows.push(cells);
        }
        // Kitty graphics placements visible in this frame.
        let mut images: Vec<ImagePlacement> = Vec::new();
        if self.image_iter.is_null() {
            let _ = unsafe { ghostty_render_state_image_iterator_new(std::ptr::null(), &mut self.image_iter) };
        }
        if !self.image_iter.is_null() {
            let _ = unsafe { ghostty_render_state_get(self.render_state, 22, &mut self.image_iter as *mut _ as *mut c_void) };
            // NOTE: animation ticking is intentionally not done here; it
            // needs a consistent app clock and a redraw scheduler. Static
            // placements show their first frame.
            while unsafe { ghostty_render_state_image_iterator_next(self.image_iter) } {
                let iget = |data: u32| -> u64 {
                    let mut v: u64 = 0;
                    let _ = unsafe { ghostty_render_state_image_get(self.image_iter, data, &mut v as *mut _ as *mut c_void) };
                    v
                };
                if iget(1) != 0 {
                    continue; // protocol: only kitty (0) supported
                }
                images.push(ImagePlacement {
                    image_id: iget(2) as u32,
                    generation: iget(3),
                    layer: iget(4) as u32,
                    z: iget(5) as i32,
                    col: iget(6) as u32 as i32,
                    row: iget(7) as u32 as i32,
                    cols: iget(8) as u16,
                    rows: iget(9) as u16,
                    cell_offset_x: iget(10) as u32 as i32,
                    cell_offset_y: iget(11) as u32 as i32,
                    pixel_w: iget(12) as u32,
                    pixel_h: iget(13) as u32,
                });
            }
        }
        let _ = unsafe { ghostty_render_state_clean(self.render_state) };

        Frame {
            rows,
            images,
            cursor,
            default_fg: colors.foreground,
            default_bg: colors.background,
            factory_fg: self.get::<Rgb>(22).unwrap_or(colors.foreground),
            factory_bg: self.get::<Rgb>(23).unwrap_or(colors.background),
            cursor_color: if colors.cursor_has_value { Some(colors.cursor) } else { None },
            palette: colors.palette,
            scrollbar: self.scrollbar(),
            alt_screen: self.alt_screen(),
            mouse_tracking: self.mouse_tracking(),
            bracketed_paste: self.bracketed_paste(),
            focus_reporting: self.focus_reporting(),
        }
    }

    // ── encoders ───────────────────────────────────────────────────────────

    fn key_encoder(&mut self) -> Option<Handle> {
        if self.key_encoder.is_null() {
            if unsafe { ghostty_key_encoder_new(std::ptr::null(), &mut self.key_encoder) } != OK {
                return None;
            }
            // Legacy Meta = ESC prefix (all platforms). macOS Option-as-alt
            // stays off so Option+char composes via IME unless the app
            // enabled kitty disambiguation (then set_from_terminal syncs
            // kitty flags and the encoder emits CSI-u for alt combos).
            let alt_esc: bool = true;
            let _ = unsafe { ghostty_key_encoder_set(self.key_encoder, 4, &alt_esc as *const bool as *const c_void) };
        }
        let _ = unsafe { ghostty_key_encoder_set_from_terminal(self.key_encoder, self.handle) };
        Some(self.key_encoder)
    }

    /// Encode a key event. action: 0 release, 1 press, 2 repeat.
    pub fn encode_key(&mut self, action: u32, key: u32, mods: u32, unshifted_cp: u32, utf8: &[u8]) -> Option<Vec<u8>> {
        let enc = self.key_encoder()?;
        let mut ev: Handle = std::ptr::null_mut();
        if unsafe { ghostty_key_event_new(std::ptr::null(), &mut ev) } != OK {
            return None;
        }
        let out = (|| {
            let _ = unsafe { ghostty_key_event_set_action(ev, action) };
            let _ = unsafe { ghostty_key_event_set_key(ev, key) };
            let _ = unsafe { ghostty_key_event_set_mods(ev, mods) };
            if unshifted_cp != 0 {
                let _ = unsafe { ghostty_key_event_set_unshifted_codepoint(ev, unshifted_cp) };
            }
            if !utf8.is_empty() {
                let gs = GhosttyString { ptr: utf8.as_ptr(), len: utf8.len() };
                let _ = unsafe { ghostty_key_event_set_utf8(ev, gs) };
            }
            let mut buf = [0u8; 256];
            let mut written: usize = 0;
            if unsafe { ghostty_key_encoder_encode(enc, ev, buf.as_mut_ptr(), buf.len(), &mut written) } != OK || written == 0 {
                return None;
            }
            Some(buf[..written].to_vec())
        })();
        unsafe { ghostty_key_event_free(ev) };
        out
    }

    fn mouse_encoder(&mut self) -> Option<Handle> {
        if self.mouse_encoder.is_null() {
            if unsafe { ghostty_mouse_encoder_new(std::ptr::null(), &mut self.mouse_encoder) } != OK {
                return None;
            }
        }
        let _ = unsafe { ghostty_mouse_encoder_set_from_terminal(self.mouse_encoder, self.handle) };
        if let Some((sw, sh, cw, ch)) = self.mouse_size {
            let size = GhosttyMouseEncoderSize {
                size: std::mem::size_of::<GhosttyMouseEncoderSize>(),
                screen_width: sw,
                screen_height: sh,
                cell_width: cw.max(1),
                cell_height: ch.max(1),
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            };
            let _ = unsafe { ghostty_mouse_encoder_set(self.mouse_encoder, 3, &size as *const _ as *const c_void) };
        }
        Some(self.mouse_encoder)
    }

    pub fn set_mouse_size(&mut self, screen_w: u32, screen_h: u32, cell_w: u32, cell_h: u32) {
        self.mouse_size = Some((screen_w, screen_h, cell_w, cell_h));
    }

    /// Encode a mouse event. action: 0 press, 1 release, 2 motion.
    /// button: 1 left, 2 right, 3 middle (ghostty numbering); ignored for motion without button (button 0).
    pub fn encode_mouse(&mut self, action: u32, button: u32, mods: u32, x_px: f32, y_px: f32) -> Option<Vec<u8>> {
        let enc = self.mouse_encoder()?;
        let mut ev: Handle = std::ptr::null_mut();
        if unsafe { ghostty_mouse_event_new(std::ptr::null(), &mut ev) } != OK {
            return None;
        }
        let out = (|| {
            let _ = unsafe { ghostty_mouse_event_set_action(ev, action) };
            let _ = unsafe { ghostty_mouse_event_set_button(ev, button) };
            let _ = unsafe { ghostty_mouse_event_set_mods(ev, mods) };
            let _ = unsafe { ghostty_mouse_event_set_position(ev, GhosttyMousePosition { x: x_px, y: y_px }) };
            let mut buf = [0u8; 64];
            let mut written: usize = 0;
            if unsafe { ghostty_mouse_encoder_encode(enc, ev, buf.as_mut_ptr(), buf.len(), &mut written) } != OK || written == 0 {
                return None;
            }
            Some(buf[..written].to_vec())
        })();
        unsafe { ghostty_mouse_event_free(ev) };
        out
    }

    /// Paste encoding (sanitization is the caller's job).
    pub fn paste_encode(bracketed: bool, data: &[u8]) -> Vec<u8> {
        let mut buf = vec![0u8; data.len() + 64];
        let mut written: usize = 0;
        let r = unsafe { ghostty_paste_encode(data.as_ptr(), data.len(), bracketed, buf.as_mut_ptr(), buf.len(), &mut written) };
        if r != OK {
            return data.to_vec();
        }
        buf.truncate(written);
        buf
    }

    // ── search ─────────────────────────────────────────────────────────────

    fn ensure_search(&mut self) -> Option<Handle> {
        if self.search.is_null() {
            if unsafe { ghostty_search_new(std::ptr::null(), &mut self.search, self.handle) } != OK {
                return None;
            }
        }
        Some(self.search)
    }

    pub fn search_set_needle(&mut self, needle: &[u8]) {
        let Some(s) = self.ensure_search() else { return };
        let gs = GhosttyString { ptr: needle.as_ptr(), len: needle.len() };
        let _ = unsafe { ghostty_search_set(s, 1, &gs as *const _ as *const c_void) };
        let _ = unsafe { ghostty_search_run(s) };
    }

    pub fn search_feed(&mut self) {
        if !self.search.is_null() {
            let _ = unsafe { ghostty_search_feed(self.search) };
        }
    }

    pub fn search_total(&mut self) -> usize {
        let Some(s) = self.ensure_search() else { return 0 };
        let mut total: usize = 0;
        let _ = unsafe { ghostty_search_get(s, 3, &mut total as *mut _ as *mut c_void) };
        total
    }

    pub fn search_selected_index(&mut self) -> usize {
        let Some(s) = self.ensure_search() else { return 0 };
        let mut idx: usize = 0;
        let _ = unsafe { ghostty_search_get(s, 4, &mut idx as *mut _ as *mut c_void) };
        idx
    }

    pub fn search_next(&mut self) {
        if let Some(s) = self.ensure_search() {
            let _ = unsafe { ghostty_search_select_next(s) };
        }
    }

    pub fn search_prev(&mut self) {
        if let Some(s) = self.ensure_search() {
            let _ = unsafe { ghostty_search_select_prev(s) };
        }
    }

    /// Viewport-coordinate match ranges (start,end inclusive-ish) for highlighting.
    pub fn search_viewport_matches(&mut self) -> Vec<((u16, u32), (u16, u32))> {
        let Some(s) = self.ensure_search() else { return Vec::new() };
        let mut storage = vec![GhosttySelection {
            start: GhosttyGridRef { node: std::ptr::null_mut(), x: 0, y: 0 },
            end: GhosttyGridRef { node: std::ptr::null_mut(), x: 0, y: 0 },
            rectangle: false,
        }; 64];
        #[repr(C)]
        struct SelBuf {
            ptr: *mut GhosttySelection,
            cap: usize,
            len: usize,
        }
        let mut buf = SelBuf { ptr: storage.as_mut_ptr(), cap: storage.len(), len: 0 };
        let r = unsafe { ghostty_search_get(s, 7, &mut buf as *mut _ as *mut c_void) };
        if r != OK {
            return Vec::new();
        }
        let n = buf.len.min(storage.len());
        let mut out = Vec::new();
        for sel in &storage[..n] {
            let (Some(a), Some(b)) = (self.point_from_grid_ref(&sel.start, POINT_VIEWPORT), self.point_from_grid_ref(&sel.end, POINT_VIEWPORT)) else {
                continue;
            };
            out.push((a, b));
        }
        out
    }
}

impl Drop for GhosttyTerm {
    fn drop(&mut self) {
        if !self.search.is_null() {
            unsafe { ghostty_search_free(self.search) };
            self.search = std::ptr::null_mut();
        }
        if !self.image_iter.is_null() {
            unsafe { ghostty_render_state_image_iterator_free(self.image_iter) };
        }
        if !self.key_encoder.is_null() {
            unsafe { ghostty_key_encoder_free(self.key_encoder) };
        }
        if !self.mouse_encoder.is_null() {
            unsafe { ghostty_mouse_encoder_free(self.mouse_encoder) };
        }
        if !self.row_cells.is_null() {
            unsafe { ghostty_render_state_row_cells_free(self.row_cells) };
        }
        if !self.row_iter.is_null() {
            unsafe { ghostty_render_state_row_iterator_free(self.row_iter) };
        }
        if !self.render_state.is_null() {
            unsafe { ghostty_render_state_free(self.render_state) };
        }
        if !self.handle.is_null() {
            unsafe { ghostty_terminal_free(self.handle) };
            self.handle = std::ptr::null_mut();
        }
        if !self.shared_raw.is_null() {
            let _ = unsafe { Arc::from_raw(self.shared_raw as *const Shared) };
            self.shared_raw = std::ptr::null_mut();
        }
    }
}

// ── key mapping helpers ────────────────────────────────────────────────────

pub mod keys {
    /// GhosttyKey enum values (subset used by GPUI key names).
    pub const UNIDENTIFIED: u32 = 0;
    pub const BACKQUOTE: u32 = 1;
    pub const BACKSLASH: u32 = 2;
    pub const BRACKET_LEFT: u32 = 3;
    pub const BRACKET_RIGHT: u32 = 4;
    pub const COMMA: u32 = 5;
    pub const EQUAL: u32 = 16;
    pub const A: u32 = 20;
    pub const MINUS: u32 = 46;
    pub const PERIOD: u32 = 47;
    pub const QUOTE: u32 = 48;
    pub const SEMICOLON: u32 = 49;
    pub const SLASH: u32 = 50;
    pub const BACKSPACE: u32 = 53;
    pub const ENTER: u32 = 58;
    pub const SPACE: u32 = 63;
    pub const TAB: u32 = 64;
    pub const DELETE: u32 = 68;
    pub const END: u32 = 69;
    pub const HOME: u32 = 71;
    pub const INSERT: u32 = 72;
    pub const PAGE_DOWN: u32 = 73;
    pub const PAGE_UP: u32 = 74;
    pub const ARROW_DOWN: u32 = 75;
    pub const ARROW_LEFT: u32 = 76;
    pub const ARROW_RIGHT: u32 = 77;
    pub const ARROW_UP: u32 = 78;
    pub const ESCAPE: u32 = 120;

    pub fn digit(d: u32) -> u32 {
        6 + d.min(9)
    }
    pub fn function(n: u32) -> u32 {
        120 + n.min(25)
    }
    pub fn letter(c: char) -> Option<u32> {
        let l = c.to_ascii_lowercase();
        if ('a'..='z').contains(&l) {
            Some(A + (l as u32 - 'a' as u32))
        } else {
            None
        }
    }
}

// mods bitflags (ghostty_key_event_set_mods / mouse mods share GhosttyMods)
pub const MODS_SHIFT: u32 = 1 << 0;
pub const MODS_CTRL: u32 = 1 << 1;
pub const MODS_ALT: u32 = 1 << 2;
pub const MODS_SUPER: u32 = 1 << 3;

#[cfg(test)]
mod tests {
    use super::*;

    fn make() -> (Arc<Shared>, GhosttyTerm) {
        let shared = Shared::new();
        (shared.clone(), GhosttyTerm::new(80, 24, &shared).unwrap())
    }

    fn text_of(row: &[FrameCell]) -> String {
        row.iter().map(|c| if c.grapheme.is_empty() { " " } else { c.grapheme.as_str() }).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn snapshot_text_styles_and_inverse() {
        let (_s, mut t) = make();
        t.vt_write(b"Hello, \x1b[1;32mworld\x1b[0m!\r\n\x1b[7mrev\x1b[0m \x1b[2;31mdimred\x1b[0m\r\n");
        let f = t.snapshot();
        assert_eq!(text_of(&f.rows[0]), "Hello, world!");
        assert_eq!(text_of(&f.rows[1]), "rev dimred");
        // 'w' of world: bold + brightened palette color (32 -> idx 2, bold -> 10).
        let w = f.rows[0].iter().find(|c| c.grapheme == "w").unwrap();
        assert!(w.attrs.bold);
        assert_eq!(w.fg, f.palette[10]);
        // Inverse cell: fg/bg swapped relative to defaults.
        let r = f.rows[1].iter().find(|c| c.grapheme == "r").unwrap();
        assert!(r.attrs.inverse);
        assert_eq!(r.fg, f.default_bg);
        assert_eq!(r.bg, f.default_fg);
        // Dim red: dim flag set.
        let d = f.rows[1].iter().find(|c| c.grapheme == "d" && c.col == 4).unwrap();
        assert!(d.attrs.dim);
    }

    #[test]
    fn hyperlink_and_osc133() {
        let (_s, mut t) = make();
        t.vt_write(b"\x1b]133;A\x07prompt$ \x1b]8;;https://example.com\x07link\x1b]8;;\x07\r\n");
        let f = t.snapshot();
        assert_eq!(text_of(&f.rows[0]), "prompt$ link");
        let l = f.rows[0].iter().find(|c| c.grapheme == "l" && c.hyperlink).expect("link cell");
        assert!(l.hyperlink);
        assert_eq!(t.hyperlink_uri_at(l.col, 0).as_deref(), Some("https://example.com"));
        // OSC 133 semantic content on the prompt cell.
        let ore = t.grid_ref(POINT_VIEWPORT, 0, 0).unwrap();
        let cell = t.cell_at(&ore).unwrap();
        let sem: u32 = t.cell_data(cell, CELL_SEMANTIC).unwrap_or(0);
        assert_ne!(sem, 0, "prompt cell should have OSC133 semantic content");
        assert!(t.line_text_screen(0, 80).starts_with("prompt$ link"));
    }

    #[test]
    fn key_encoder_legacy_then_kitty() {
        let (_s, mut t) = make();
        // Ctrl+C legacy = 0x03.
        let out = t.encode_key(1, keys::letter('c').unwrap(), MODS_CTRL, 'c' as u32, &[]).unwrap();
        assert_eq!(out, vec![3]);
        // Enable kitty disambiguate (CSI >1u) via the VT stream; the
        // encoder syncs flags from the terminal.
        t.vt_write(b"\x1b[>1u");
        let out = t.encode_key(1, keys::letter('c').unwrap(), MODS_CTRL, 'c' as u32, &[]).unwrap();
        assert_eq!(out, b"\x1b[99;5u");
        // Report-events (flags 3): release gets :3 suffix.
        t.vt_write(b"\x1b[>3u");
        let out = t.encode_key(0, keys::letter('c').unwrap(), MODS_CTRL, 'c' as u32, &[]).unwrap();
        assert_eq!(out, b"\x1b[99;5:3u");
        // With event reporting on, even F1 takes the CSI form with an
        // explicit press event type (lib behavior, not legacy SS3).
        let out = t.encode_key(1, keys::function(1), 0, 0, &[]).unwrap();
        assert_eq!(out, b"\x1b[1;1:1P");
    }

    #[test]
    fn mouse_encoder_sgr() {
        let (_s, mut t) = make();
        t.set_mouse_size(800, 480, 10, 20);
        t.vt_write(b"\x1b[?1000h\x1b[?1006h");
        let out = t.encode_mouse(0, 1, 0, 15.0, 25.0).expect("mouse press encoded");
        // SGR press left, cell (1,1) 0-based -> coords (2,2) 1-based.
        assert_eq!(out, b"\x1b[<0;2;2M", "got {:?}", String::from_utf8_lossy(&out));
        let out = t.encode_mouse(1, 1, 0, 15.0, 25.0).expect("mouse release encoded");
        assert_eq!(out, b"\x1b[<0;2;2m");
    }

    #[test]
    fn mouse_wheel_buttons() {
        let (_s, mut t) = make();
        t.set_mouse_size(800, 480, 10, 20);
        t.vt_write(b"\x1b[?1000h\x1b[?1006h");
        // FOUR = wheel up (SGR 64), FIVE = wheel down (SGR 65).
        let up = t.encode_mouse(0, 4, 0, 15.0, 25.0).expect("wheel up");
        assert_eq!(up, b"\x1b[<64;2;2M", "got {:?}", String::from_utf8_lossy(&up));
        let down = t.encode_mouse(0, 5, 0, 15.0, 25.0).expect("wheel down");
        assert_eq!(down, b"\x1b[<65;2;2M", "got {:?}", String::from_utf8_lossy(&down));
    }

    #[test]
    fn kitty_graphics_placement_and_pixels() {
        let (_s, mut t) = make();
        // 2x1 RGB image (red, green): transmit only (a=t), then place at
        // (0,0) spanning 2x1 cells. Placements need surface pixel geometry
        // (resize with cell px) before the render state will report them.
        t.resize(80, 24, 10, 20);
        t.vt_write(b"\x1b_Ga=t,i=31,f=24,s=2,v=1,q=2;/wAAAP8A\x1b\\\x1b_Ga=p,i=31,p=1,c=2,r=1,q=2\x1b\\");
        let f = t.snapshot();
        assert_eq!(f.images.len(), 1, "placements: {:?}", f.images.len());
        let p = &f.images[0];
        assert_eq!(p.image_id, 31);
        assert_eq!((p.col, p.row, p.cols, p.rows), (0, 0, 2, 1));
        // Render-state pixel size is the destination size in px (2 cells x 10px, 1 x 20px).
        assert_eq!((p.pixel_w, p.pixel_h), (20, 20));
        let (w, h, px, fmt) = t.image_pixels(31).expect("pixels");
        assert_eq!((w, h, fmt), (2, 1, 0));
        assert_eq!(px, vec![255, 0, 0, 0, 255, 0]);
    }

    #[test]
    fn wide_cells_columns() {
        // Regression: wide-char tail cells must not shift following text.
        // 'b' after a wide glyph belongs at grid column 3, not 4.
        let (_s, mut t) = make();
        t.resize(80, 24, 10, 20);
        for s in ["a\u{1f680}b", "a\u{3042}b", "a\u{e0b0}b", "a\u{2699}b"] {
            t.vt_write(b"\x1b[2J\x1b[H");
            t.vt_write(s.as_bytes());
            let f = t.snapshot();
            let b = f.rows[0].iter().find(|c| c.grapheme == "b").expect("b cell");
            let wide_w = f.rows[0].iter().find(|c| c.col == 1).unwrap().width;
            if s.contains('\u{1f680}') || s.contains('\u{3042}') {
                assert_eq!(wide_w, 2, "{s:?}");
                assert_eq!(b.col, 3, "{s:?}: b at wrong column");
            } else {
                assert_eq!(wide_w, 1, "{s:?}");
                assert_eq!(b.col, 2, "{s:?}: b at wrong column");
            }
            // No rendered cell may sit on the wide tail column.
            if wide_w == 2 {
                assert!(f.rows[0].iter().all(|c| c.col != 2 || c.grapheme.is_empty()));
            }
        }
    }

    #[test]
    fn right_prompt_columns() {
        // Right-aligned prompt text via cursor movement or space padding
        // must land at the correct grid column in the snapshot (the
        // frontend blank-cell fix depends on these columns being exact).
        let (_s, mut t) = make();
        t.resize(80, 24, 10, 20);
        for (bytes, want_col) in [
            (b"$ \x1b[58CPATH\r\n".as_slice(), 60u16),
            (b"$ \x1b[60GPATH\r\n".as_slice(), 59),
            (b"$ \x1b[1;60HPATH\r\n".as_slice(), 59),
        ] {
            t.vt_write(b"\x1b[2J\x1b[H");
            t.vt_write(bytes);
            let f = t.snapshot();
            let pcol = f.rows[0].iter().find(|c| c.grapheme == "P").map(|c| c.col);
            assert_eq!(pcol, Some(want_col), "bytes: {:?}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn search_and_selection_copy() {
        let (_s, mut t) = make();
        t.vt_write(b"error one\r\nall good\r\nerror two error three\r\n");
        t.search_set_needle(b"error");
        assert_eq!(t.search_total(), 3);
        t.search_next();
        let idx = t.search_selected_index();
        assert!(idx < 3);
        t.search_feed();
        let matches = t.search_viewport_matches();
        assert!(!matches.is_empty(), "viewport matches");
        // Select "error" on line 0 via grid refs (SCREEN tag), copy it.
        let sel = ((0u16, 0u32), (4u16, 0u32), false);
        t.set_selection(Some(sel));
        let copied = t.selection_to_string().expect("selection text");
        assert_eq!(copied, "error");
    }

    #[test]
    fn scroll_and_resize() {
        let (_s, mut t) = make();
        for i in 0..30 {
            t.vt_write(format!("line{i:02}\r\n").as_bytes());
        }
        let f = t.snapshot();
        // 30 lines + trailing newline into 24 rows: 7 scrollback rows.
        assert_eq!(f.scrollbar.0, 31, "total rows grew: {:?}", f.scrollbar);
        assert_eq!(f.scrollbar.1, 7, "at bottom: {:?}", f.scrollbar);
        t.scroll_delta(-1000);
        let f2 = t.snapshot();
        assert_eq!(f2.scrollbar.1, 0, "scrolled to top");
        t.resize(40, 10, 8, 16);
        let f3 = t.snapshot();
        assert_eq!(f3.rows.len(), 10);
    }
}

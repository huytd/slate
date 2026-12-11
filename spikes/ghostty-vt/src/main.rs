//! Minimal libghostty-vt FFI spike: create a terminal, feed VT bytes
//! (style + OSC 8 hyperlink + OSC 133 prompt mark), read cells back.
//! Hand-written bindings for the handful of symbols used; see the C
//! headers in ../xc/.../Headers/ghostty/vt/ for the full API.
use std::ffi::{c_int, c_uchar, c_void};

type GhosttyTerminal = *mut c_void;
type GhosttyResult = c_int;
const GHOSTTY_SUCCESS: GhosttyResult = 0;

#[repr(C)]
struct GhosttyPoint {
    tag: u32,
    _pad0: u32,
    // GhosttyPointValue union at offset 8: coordinate { x: u16, y: u32 }.
    x: u16,
    _pad1: u16,
    y: u32,
    _pad2: [u64; 1],
}

#[repr(C)]
struct GhosttyGridRef {
    node: *mut c_void,
    x: u16,
    y: u16,
}

extern "C" {
    fn ghostty_terminal_new(
        allocator: *const c_void,
        terminal: *mut GhosttyTerminal,
        cols: u16,
        rows: u16,
    ) -> GhosttyResult;
    fn ghostty_terminal_free(terminal: GhosttyTerminal);
    fn ghostty_terminal_vt_write(terminal: GhosttyTerminal, data: *const c_uchar, len: usize);
    fn ghostty_terminal_grid_ref(
        terminal: GhosttyTerminal,
        point: GhosttyPoint,
        out: *mut GhosttyGridRef,
    ) -> GhosttyResult;
    fn ghostty_grid_ref_cell(oref: *const GhosttyGridRef, out_cell: *mut u64) -> GhosttyResult;
    fn ghostty_cell_get(cell: u64, data: u32, out: *mut c_void) -> GhosttyResult;
}

const POINT_TAG_ACTIVE: u32 = 0;
const CELL_DATA_CODEPOINT: u32 = 1;
const CELL_DATA_HAS_TEXT: u32 = 4;
const CELL_DATA_HAS_HYPERLINK: u32 = 7;
const CELL_DATA_SEMANTIC_CONTENT: u32 = 9;

fn cell_data<T: Default>(cell: u64, what: u32) -> T {
    let mut v = T::default();
    let r = unsafe { ghostty_cell_get(cell, what, &mut v as *mut T as *mut c_void) };
    assert_eq!(r, GHOSTTY_SUCCESS, "ghostty_cell_get({what}) failed: {r}");
    v
}

fn main() {
    let mut term: GhosttyTerminal = std::ptr::null_mut();
    let r = unsafe { ghostty_terminal_new(std::ptr::null(), &mut term, 80, 24) };
    assert_eq!(r, GHOSTTY_SUCCESS);
    assert!(!term.is_null());

    // OSC 133 prompt start, styled text, OSC 8 hyperlink.
    let input: &[u8] = b"\x1b]133;A\x07prompt$ \x1b[1;32mHello\x1b[0m, world!\r\n\
        \x1b]8;;https://example.com\x07link\x1b]8;;\x07 done\r\n";
    unsafe { ghostty_terminal_vt_write(term, input.as_ptr(), input.len()) };

    let mut lines: Vec<String> = Vec::new();
    let mut hyperlink_cols: Vec<u16> = Vec::new();
    let mut prompt_semantic_live = false;
    for y in 0..3u32 {
        let mut line = String::new();
        for x in 0..40u16 {
            let point = GhosttyPoint { tag: POINT_TAG_ACTIVE, _pad0: 0, x, _pad1: 0, y, _pad2: [0] };
            let mut oref = GhosttyGridRef { node: std::ptr::null_mut(), x: 0, y: 0 };
            if unsafe { ghostty_terminal_grid_ref(term, point, &mut oref) } != GHOSTTY_SUCCESS {
                continue;
            }
            let mut cell: u64 = 0;
            assert_eq!(unsafe { ghostty_grid_ref_cell(&oref, &mut cell) }, GHOSTTY_SUCCESS);
            let cp: u32 = cell_data(cell, CELL_DATA_CODEPOINT);
            let has_text: bool = cell_data(cell, CELL_DATA_HAS_TEXT);
            if has_text && cp != 0 {
                line.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
            } else {
                line.push(' ');
            }
            let has_link: bool = cell_data(cell, CELL_DATA_HAS_HYPERLINK);
            if has_link && y == 1 {
                hyperlink_cols.push(x);
            }
            if y == 0 && x == 0 {
                let semantic: u32 = cell_data(cell, CELL_DATA_SEMANTIC_CONTENT);
                // GhosttyCellSemanticContent: 0 = none, 1 = prompt, ...
                prompt_semantic_live = semantic != 0;
                println!("cell(0,0) semantic_content={semantic}");
            }
        }
        lines.push(line.trim_end().to_string());
    }

    for (i, l) in lines.iter().enumerate() {
        println!("line{i}: {l:?}");
    }
    println!("hyperlink cols on line1: {hyperlink_cols:?}");
    println!("osc133 prompt marked: {prompt_semantic_live}");

    assert!(lines[0].contains("prompt$ Hello, world!"), "line0: {:?}", lines[0]);
    assert!(lines[1].starts_with("link done"), "line1: {:?}", lines[1]);
    assert_eq!(hyperlink_cols, vec![0, 1, 2, 3]);

    unsafe { ghostty_terminal_free(term) };
    println!("SPIKE OK");
}

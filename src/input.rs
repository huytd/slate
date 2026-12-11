//! Single-line text input entity: IME-aware (EntityInputHandler), mouse selection,
//! word motions, copy/cut/paste, and Enter/Escape/Changed events for the owner.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels,
    Point, ShapedLine, SharedString, Style, TextRun, UTF16Selection, Window, actions, div,
    fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::Col;

actions!(
    slate_input,
    [
        InputBackspace,
        InputDelete,
        InputLeft,
        InputRight,
        InputSelectLeft,
        InputSelectRight,
        InputHome,
        InputEnd,
        InputSelectHome,
        InputSelectEnd,
        InputWordLeft,
        InputWordRight,
        InputSelectWordLeft,
        InputSelectWordRight,
        InputDeleteWordLeft,
        InputDeleteWordRight,
        InputDeleteToStart,
        InputSelectAll,
        InputCopy,
        InputCut,
        InputPaste,
        InputUndo,
        InputRedo,
        InputEnter,
        InputEscape,
    ]
);

#[derive(Clone, Debug)]
pub enum InputEvent {
    Enter,
    Escape,
    Changed,
}

impl gpui::EventEmitter<InputEvent> for TextInput {}

pub struct TextInput {
    pub focus_handle: FocusHandle,
    pub content: SharedString,
    pub placeholder: SharedString,
    /// byte range
    pub selected_range: Range<usize>,
    pub selection_reversed: bool,
    pub font_size: f32,
    pub font_family: SharedString,
    pub text_color: Col,
    pub placeholder_color: Col,
    pub selection_color: Col,
    pub cursor_color: Col,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    undo_stack: Vec<(SharedString, Range<usize>)>,
    redo_stack: Vec<(SharedString, Range<usize>)>,
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: "".into(),
            selected_range: 0..0,
            selection_reversed: false,
            font_size: 13.0,
            font_family: gpui::font(crate::icons::UI_FAMILY).family,
            text_color: gpui::hsla(0.0, 0.0, 0.0, 1.0),
            placeholder_color: gpui::hsla(0.0, 0.0, 0.5, 1.0),
            selection_color: gpui::hsla(0.6, 0.5, 0.7, 0.4),
            cursor_color: gpui::hsla(0.0, 0.0, 0.0, 1.0),
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            undo_stack: vec![],
            redo_stack: vec![],
        }
    }

    pub fn set_style(&mut self, text: Col, placeholder: Col, selection: Col, cursor: Col, font_size: f32, family: SharedString) {
        self.text_color = text;
        self.placeholder_color = placeholder;
        self.selection_color = selection;
        self.cursor_color = cursor;
        self.font_size = font_size;
        self.font_family = family;
    }

    pub fn set_content(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.content = text.into();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        cx.notify();
    }

    pub fn select_all(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn push_undo(&mut self) {
        self.undo_stack.push((self.content.clone(), self.selected_range.clone()));
        if self.undo_stack.len() > 200 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    // ── actions ───────────────────────────────────────────────────────────────

    fn left(&mut self, _: &InputLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx);
        }
    }

    fn right(&mut self, _: &InputRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx);
        }
    }

    fn select_left(&mut self, _: &InputSelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &InputSelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn word_left(&mut self, _: &InputWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_left_at(self.cursor_offset()), window, cx);
    }

    fn word_right(&mut self, _: &InputWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_right_at(self.cursor_offset()), window, cx);
    }

    fn select_word_left(&mut self, _: &InputSelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.word_left_at(self.cursor_offset()), window, cx);
    }

    fn select_word_right(&mut self, _: &InputSelectWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.word_right_at(self.cursor_offset()), window, cx);
    }

    fn home(&mut self, _: &InputHome, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &InputEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn select_home(&mut self, _: &InputSelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_end(&mut self, _: &InputSelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &InputBackspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &InputDelete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_left(&mut self, _: &InputDeleteWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.word_left_at(self.cursor_offset()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_right(&mut self, _: &InputDeleteWordRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.word_right_at(self.cursor_offset()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_to_start(&mut self, _: &InputDeleteToStart, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(0, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn select_all_action(&mut self, _: &InputSelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.select_all(window, cx);
    }

    fn copy(&mut self, _: &InputCopy, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &InputCut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn paste(&mut self, _: &InputPaste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn undo(&mut self, _: &InputUndo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((content, sel)) = self.undo_stack.pop() {
            self.redo_stack.push((self.content.clone(), self.selected_range.clone()));
            self.content = content;
            self.selected_range = sel;
            self.selection_reversed = false;
            self.changed(window, cx);
        }
    }

    fn redo(&mut self, _: &InputRedo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((content, sel)) = self.redo_stack.pop() {
            self.undo_stack.push((self.content.clone(), self.selected_range.clone()));
            self.content = content;
            self.selected_range = sel;
            self.selection_reversed = false;
            self.changed(window, cx);
        }
    }

    fn enter(&mut self, _: &InputEnter, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Enter);
    }

    fn escape(&mut self, _: &InputEscape, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Escape);
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        self.focus_handle.focus(window, cx);
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    // ── boundaries ────────────────────────────────────────────────────────────

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(idx, _)| (idx < offset).then_some(idx)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(idx, _)| (idx > offset).then_some(idx)).unwrap_or(self.content.len())
    }

    fn word_left_at(&self, offset: usize) -> usize {
        let s = &self.content[..offset.min(self.content.len())];
        let mut pos = s.len();
        let is_w = |c: char| c.is_alphanumeric() || c == '_';
        let prev = |i: usize| s[..i].chars().next_back();
        while pos > 0 && prev(pos).is_some_and(|c| c.is_whitespace()) {
            pos -= prev(pos).unwrap().len_utf8();
        }
        let k = prev(pos).map(|c| is_w(c));
        while pos > 0 && prev(pos).is_some_and(|c| is_w(c) == k.unwrap_or(false) && !c.is_whitespace()) {
            pos -= prev(pos).unwrap().len_utf8();
        }
        pos
    }

    fn word_right_at(&self, offset: usize) -> usize {
        let s = &self.content[offset.min(self.content.len())..];
        let base = offset.min(self.content.len());
        let mut pos = 0usize;
        let is_w = |c: char| c.is_alphanumeric() || c == '_';
        let next = |i: usize| s[i..].chars().next();
        while pos < s.len() && next(pos).is_some_and(|c| c.is_whitespace()) {
            pos += next(pos).unwrap().len_utf8();
        }
        let k = next(pos).map(is_w);
        while pos < s.len() && next(pos).is_some_and(|c| is_w(c) == k.unwrap_or(false) && !c.is_whitespace()) {
            pos += next(pos).unwrap().len_utf8();
        }
        base + pos
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref()) else { return 0 };
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        if position.y < bounds.top() {
            return 0;
        }
        line.closest_index_for_x(position.x - bounds.left())
    }

    // ── utf16 conversion ──────────────────────────────────────────────────────

    fn offset_from_utf16(&self, offset: usize) -> usize {
        to_utf8_offset(&self.content, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        to_utf16_offset(&self.content, offset)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

pub fn to_utf8_offset(content: &str, offset: usize) -> usize {
    let mut utf16 = 0usize;
    let mut utf8 = 0usize;
    for ch in content.chars() {
        if utf16 >= offset {
            break;
        }
        utf16 += ch.len_utf16();
        utf8 += ch.len_utf8();
    }
    utf8
}

pub fn to_utf16_offset(content: &str, offset: usize) -> usize {
    let mut utf16 = 0usize;
    for (i, ch) in content.char_indices() {
        if i >= offset {
            break;
        }
        utf16 += ch.len_utf16();
    }
    utf16
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(&mut self, _ignore: bool, _window: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected_range), reversed: self.selection_reversed })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.push_undo();
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).unwrap_or_else(|| self.selected_range.clone());
        let range = range.start.min(self.content.len())..range.end.min(self.content.len());
        let new_text: String = new_text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        self.content = (self.content[..range.start].to_owned() + &new_text + &self.content[range.end..]).into();
        let at = range.start + new_text.len();
        self.selected_range = at..at;
        self.selection_reversed = false;
        self.changed(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = new_selected_range_utf16;
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(bounds.left() + last_layout.x_for_index(range.start), bounds.top()),
            point(bounds.left() + last_layout.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        let utf8_index = last_layout.closest_index_for_x(line_point.x);
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _id: Option<&GlobalElementId>, _inspector: Option<&InspectorElementId>, _window: &mut Window, _cx: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window_request_layout(_window, style, _cx), ())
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
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected = input.selected_range.clone();
        let cursor = if input.selection_reversed { selected.start } else { selected.end };
        let font_size = px(input.font_size);
        let font = gpui::Font { family: input.font_family.clone(), ..gpui::font(input.font_family.clone()) };
        let is_placeholder = content.is_empty();
        let (display, color) = if is_placeholder { (input.placeholder.clone(), input.placeholder_color) } else { (content, input.text_color) };
        let run = TextRun { len: display.len(), font, color, background_color: None, underline: None, strikethrough: None };
        let line = window.text_system().shape_line(display, font_size, &[run], None);
        let focused = input.focus_handle.is_focused(window);
        let height = bounds.bottom() - bounds.top();
        let (selection, cursor_quad) = if !is_placeholder && !selected.is_empty() {
            (
                Some(fill(Bounds::from_corners(point(bounds.left() + line.x_for_index(selected.start), bounds.top()), point(bounds.left() + line.x_for_index(selected.end), bounds.bottom())), input.selection_color)),
                None,
            )
        } else if focused && !is_placeholder {
            (
                None,
                Some(fill(Bounds::new(point(bounds.left() + line.x_for_index(cursor.min(line.text.len())), bounds.top() + px(2.)), size(px(1.5), height - px(4.))), input.cursor_color)),
            )
        } else if focused {
            (
                None,
                Some(fill(Bounds::new(point(bounds.left(), bounds.top() + px(2.)), size(px(1.5), height - px(4.))), input.cursor_color)),
            )
        } else {
            (None, None)
        };
        PrepaintState { line: Some(line), cursor: cursor_quad, selection }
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
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        if let Some(sel) = prepaint.selection.take() {
            window.paint_quad(sel);
        }
        let height = bounds.bottom() - bounds.top();
        let line = prepaint.line.take().unwrap();
        // vertically centre the single line in the field
        let origin = point(bounds.left(), bounds.top() + (height - px(self.input.read(cx).font_size * 1.4)).max(px(0.)) / 2.0);
        line.paint(origin, px(self.input.read(cx).font_size * 1.4), gpui::TextAlign::Left, None, window, cx).unwrap();
        if let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }
        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
        });
    }
}

fn window_request_layout(window: &mut Window, style: Style, cx: &mut App) -> LayoutId {
    window.request_layout(style, [], cx)
}

impl gpui::Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .key_context("SlateInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_start))
            .on_action(cx.listener(Self::select_all_action))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::escape))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .size_full()
            .child(TextElement { input: cx.entity() })
    }
}

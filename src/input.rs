//! Single-line text input with full IME support (adapted from GPUI's input example).

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions,
    div, fill, point, prelude::*, px, relative, rgba, size, Element,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

use crate::theme;

actions!(
    text_input,
    [Backspace, Delete, Left, Right, Up, Down, SelectLeft, SelectRight, SelectAll, Home, End, Paste, Cut, Copy, Submit, SubmitPrev, Cancel]
);

pub enum InputEvent {
    Submit,
    SubmitPrev,
    Cancel,
    Changed,
    /// Single-line inputs only: lets a list below the field be navigated.
    Up,
    Down,
}

pub fn bind_keys(cx: &mut App) {
    use gpui::KeyBinding;
    let c = Some("TextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new(modk!("a"), SelectAll, c),
        KeyBinding::new(modk!("v"), Paste, c),
        KeyBinding::new(modk!("c"), Copy, c),
        KeyBinding::new(modk!("x"), Cut, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("ctrl-a", Home, c),
        KeyBinding::new("ctrl-e", End, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("shift-enter", SubmitPrev, c),
        KeyBinding::new("escape", Cancel, c),
    ]);
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    multiline: bool,
    mask: bool,
    min_rows: usize,
    /// One shaped line per text line from the last paint: (byte offset of line start, shaped line).
    layouts: Vec<(usize, ShapedLine)>,
    layout_text: SharedString,
    line_height: Pixels,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl TextInput {
    pub fn new(placeholder: &str, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.to_string().into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            multiline: false,
            mask: false,
            min_rows: 1,
            layouts: Vec::new(),
            layout_text: "".into(),
            line_height: px(18.),
            last_bounds: None,
            is_selecting: false,
        }
    }

    /// A multi-line text area: Enter inserts a newline, up/down move between lines.
    pub fn multiline(placeholder: &str, min_rows: usize, cx: &mut Context<Self>) -> Self {
        let mut t = Self::new(placeholder, cx);
        t.multiline = true;
        t.min_rows = min_rows.max(1);
        t
    }

    /// Show every character as a bullet (password fields).
    pub fn set_mask(&mut self, mask: bool, cx: &mut Context<Self>) {
        self.mask = mask;
        cx.notify();
    }

    pub fn set_placeholder(&mut self, text: &str, cx: &mut Context<Self>) {
        self.placeholder = text.to_string().into();
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    pub fn select_all_text(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    pub fn set_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.content = text.to_string().into();
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn line_start(&self, offset: usize) -> usize {
        if !self.multiline {
            return 0;
        }
        self.content[..offset].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, offset: usize) -> usize {
        if !self.multiline {
            return self.content.len();
        }
        self.content[offset..].find('\n').map_or(self.content.len(), |i| offset + i)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let o = self.line_start(self.cursor_offset());
        self.move_to(o, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let o = self.line_end(self.cursor_offset());
        self.move_to(o, window, cx);
    }

    fn vertical(&mut self, dir: isize, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.cursor_offset();
        if !self.multiline || self.layouts.is_empty() || self.layout_text != self.content {
            let o = if dir < 0 { 0 } else { self.content.len() };
            self.move_to(o, window, cx);
            return;
        }
        let li = self.content[..cur].matches('\n').count();
        let target = li as isize + dir;
        if target < 0 {
            self.move_to(0, window, cx);
        } else if target as usize >= self.layouts.len() {
            self.move_to(self.content.len(), window, cx);
        } else {
            let (start, line) = &self.layouts[li];
            let x = line.x_for_index(cur - start);
            let (tstart, tline) = &self.layouts[target as usize];
            let idx = tstart + tline.closest_index_for_x(x);
            self.move_to(idx, window, cx);
        }
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            cx.emit(InputEvent::Up);
            return;
        }
        self.vertical(-1, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            cx.emit(InputEvent::Down);
            return;
        }
        self.vertical(1, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.replace_text_in_range(None, "\n", window, cx);
        } else {
            cx.emit(InputEvent::Submit);
        }
    }

    fn submit_prev(&mut self, _: &SubmitPrev, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.replace_text_in_range(None, "\n", window, cx);
        } else {
            cx.emit(InputEvent::SubmitPrev);
        }
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Cancel);
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let t = if self.multiline { text.replace("\r\n", "\n") } else { text.replace(['\n', '\r'], " ") };
            self.replace_text_in_range(None, &t, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() || self.layouts.is_empty() || self.layout_text != self.content {
            return 0;
        }
        let Some(bounds) = self.last_bounds.as_ref() else { return 0 };
        if position.y < bounds.top() {
            return 0;
        }
        let row = ((position.y - bounds.top()) / self.line_height).floor() as usize;
        if row >= self.layouts.len() {
            return self.content.len();
        }
        let (start, line) = &self.layouts[row];
        let idx = line.closest_index_for_x(position.x - bounds.left());
        if self.mask {
            // Shaped text is one 3-byte bullet per char; map back to a byte offset in the content.
            let text = &self.content[*start..];
            let n = idx / 3;
            return start + text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
        }
        start + idx
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf16, mut utf8) = (0, 0);
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = if self.multiline { new_text.replace("\r\n", "\n") } else { new_text.replace(['\n', '\r'], " ") };
        self.content =
            (self.content[0..range.start].to_owned() + &new_text + &self.content[range.end..]).into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..]).into();
        self.marked_range = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|s| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + s.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + s.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.layouts.is_empty() || self.layout_text != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let li = self.content[..range.start].matches('\n').count().min(self.layouts.len() - 1);
        let (start, line) = &self.layouts[li];
        let end = range.end.min(self.line_end(range.start)).max(range.start);
        let top = bounds.top() + self.line_height * li as f32;
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start - start), top),
            point(bounds.left() + line.x_for_index(end - start), top + self.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?.localize(&point)?;
        if self.layout_text != self.content {
            return None;
        }
        Some(self.offset_to_utf16(self.index_for_mouse_position(point)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    lines: Vec<(usize, ShapedLine)>,
    text: SharedString,
    line_height: Pixels,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
}

fn runs_for_line(start: usize, len: usize, marked: Option<&Range<usize>>, base: &TextRun) -> Vec<TextRun> {
    if len == 0 {
        return vec![];
    }
    let end = start + len;
    match marked {
        Some(m) if m.start < end && m.end > start => {
            let s = m.start.max(start) - start;
            let e = m.end.min(end) - start;
            vec![
                TextRun { len: s, ..base.clone() },
                TextRun {
                    len: e - s,
                    underline: Some(UnderlineStyle { color: Some(base.color), thickness: px(1.0), wavy: false }),
                    ..base.clone()
                },
                TextRun { len: len - e, ..base.clone() },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect()
        }
        _ => vec![TextRun { len, ..base.clone() }],
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let rows = if input.multiline {
            (input.content.matches('\n').count() + 1).max(input.min_rows)
        } else {
            1
        };
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (window.line_height() * rows as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let marked = input.marked_range.clone();
        let style = window.text_style();
        let lh = window.line_height();
        let font_size = style.font_size.to_pixels(window.rem_size());

        let mask = input.mask;
        // byte offset within a line -> byte offset within its (possibly masked) shaped text
        let shaped_idx = move |line: &str, off: usize| -> usize {
            if mask { line[..off.min(line.len())].chars().count() * 3 } else { off }
        };
        let mut lines: Vec<(usize, ShapedLine)> = Vec::new();
        if content.is_empty() {
            let ph = input.placeholder.clone();
            let run = TextRun {
                len: ph.len(),
                font: style.font(),
                color: theme::faint().into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            lines.push((0, window.text_system().shape_line(ph.clone(), font_size, &[run], None)));
        } else {
            let base = TextRun {
                len: 0,
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let mut start = 0;
            for l in content.split('\n') {
                let runs = runs_for_line(start, l.len(), marked.as_ref(), &base);
                let shaped = if input.mask {
                    let masked = "•".repeat(l.chars().count());
                    let run = TextRun { len: masked.len(), ..base.clone() };
                    window.text_system().shape_line(masked.into(), font_size, &[run], None)
                } else {
                    window.text_system().shape_line(l.to_string().into(), font_size, &runs, None)
                };
                lines.push((start, shaped));
                start += l.len() + 1;
            }
        }

        let line_at = |off: usize| -> usize {
            if content.is_empty() { 0 } else { content[..off.min(content.len())].matches('\n').count() }
        };

        let mut selections = Vec::new();
        let mut cursor_q = None;
        if selected.is_empty() {
            let li = line_at(cursor).min(lines.len() - 1);
            let (st, line) = &lines[li];
            let x = if content.is_empty() {
                px(0.)
            } else {
                let ltxt = content[*st..].split('\n').next().unwrap_or("");
                line.x_for_index(shaped_idx(ltxt, cursor - st))
            };
            cursor_q = Some(fill(
                Bounds::new(point(bounds.left() + x, bounds.top() + lh * li as f32), size(px(1.5), lh)),
                theme::accent(),
            ));
        } else {
            for li in line_at(selected.start)..=line_at(selected.end) {
                let (st, line) = &lines[li];
                let line_len = if li + 1 < lines.len() { lines[li + 1].0 - st - 1 } else { content.len() - st };
                let a = selected.start.max(*st) - st;
                let b = selected.end.min(st + line_len) - st;
                let ltxt = &content[*st..*st + line_len];
                let (a, b) = (shaped_idx(ltxt, a), shaped_idx(ltxt, b));
                let top = bounds.top() + lh * li as f32;
                // Extend over the newline so multi-line selections look contiguous.
                let extra = if li < line_at(selected.end) { px(6.) } else { px(0.) };
                selections.push(fill(
                    Bounds::from_corners(
                        point(bounds.left() + line.x_for_index(a), top),
                        point(bounds.left() + line.x_for_index(b.max(a)) + extra, top + lh),
                    ),
                    rgba(0x4f8cff55),
                ));
            }
        }
        PrepaintState { lines, text: content, line_height: lh, cursor: cursor_q, selections }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        for sel in prepaint.selections.drain(..) {
            window.paint_quad(sel);
        }
        let lh = prepaint.line_height;
        let lines = std::mem::take(&mut prepaint.lines);
        for (i, (_, line)) in lines.iter().enumerate() {
            line.paint(point(bounds.origin.x, bounds.origin.y + lh * i as f32), lh, gpui::TextAlign::Left, None, window, cx)
                .ok();
        }
        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
        let text = prepaint.text.clone();
        self.input.update(cx, |input, _| {
            input.layouts = if text.is_empty() { Vec::new() } else { lines };
            input.layout_text = text;
            input.line_height = lh;
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        div()
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::submit_prev))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .px_2()
            .py(px(5.))
            .rounded_md()
            .bg(theme::bg())
            .border_1()
            .border_color(if focused { theme::accent() } else { theme::border() })
            .text_color(theme::text())
            .text_size(px(13.))
            .overflow_hidden()
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

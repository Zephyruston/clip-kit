//! Search input widget with a pure text-editing core.
//!
//! The core is GPUI-independent so UTF-8/UTF-16 mapping, grapheme editing and
//! IME preedit/commit behavior can be tested without a window.

use std::cell::Cell;
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, LayoutId,
    MouseButton, MouseDownEvent, Pixels, Point, Render, ShapedLine, SharedString, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative,
    rgb, rgba, size, svg,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::ui::icons::CLOSE_SVG;

const INPUT_FG: u32 = 0xc8d0dc;
const INPUT_DIM: u32 = 0x7d8797;
const INPUT_FAINT: u32 = 0x4b5566;
const INPUT_ACCENT: u32 = 0xffb86c;

actions!(
    search_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Paste,
        Cut,
        Copy,
        Home,
        End,
        ShowCharacterPalette,
    ]
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchInputChanged;

/// Pure editing state using UTF-8 byte offsets for storage and UTF-16 ranges
/// at the platform boundary.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchCore {
    content: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
}

impl std::fmt::Debug for SearchCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchCore")
            .field("content_chars", &self.content.chars().count())
            .field("selected", &self.selected_range)
            .field("selection_reversed", &self.selection_reversed)
            .field(
                "marked_chars",
                &self
                    .marked_range
                    .as_ref()
                    .and_then(|range| self.content.get(range.clone()))
                    .map(|text| text.chars().count()),
            )
            .finish()
    }
}

impl Default for SearchCore {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchCore {
    pub fn new() -> Self {
        Self {
            content: String::new(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
        }
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    pub fn byte_len(&self) -> usize {
        self.content.len()
    }

    pub fn selected_range(&self) -> &Range<usize> {
        &self.selected_range
    }

    pub fn selection_reversed(&self) -> bool {
        self.selection_reversed
    }

    pub fn marked_range(&self) -> Option<&Range<usize>> {
        self.marked_range.as_ref()
    }

    pub fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        if self.selected_range.is_empty() {
            None
        } else {
            self.content.get(self.selected_range.clone())
        }
    }

    fn normalize_offset(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.content.len());
        while offset > 0 && !self.content.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn normalize_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.normalize_offset(range.start.min(range.end));
        let end = self.normalize_offset(range.end.max(range.start)).max(start);
        start..end
    }

    pub fn offset_from_utf16(&self, offset_utf16: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset_utf16 {
                break;
            }
            let next = utf16_count + ch.len_utf16();
            if next > offset_utf16 {
                break;
            }
            utf16_count = next;
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    pub fn offset_to_utf16(&self, offset_utf8: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset_utf8 {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(range_utf16.start.min(range_utf16.end));
        let end = self.offset_from_utf16(range_utf16.end.max(range_utf16.start));
        self.normalize_range(start..end)
    }

    pub fn text_for_range(
        &self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
    ) -> String {
        let range = self.normalize_range(self.range_from_utf16(&range_utf16));
        actual_range.replace(self.range_to_utf16(&range));
        self.content.get(range).unwrap_or_default().to_owned()
    }

    pub fn previous_boundary(&self, offset: usize) -> usize {
        let offset = self.normalize_offset(offset);
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    pub fn next_boundary(&self, offset: usize) -> usize {
        let offset = self.normalize_offset(offset);
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    pub fn move_to(&mut self, offset: usize) -> bool {
        let offset = self.normalize_offset(offset);
        let changed = self.selected_range != (offset..offset) || self.selection_reversed;
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        changed
    }

    pub fn select_to(&mut self, offset: usize) -> bool {
        let offset = self.normalize_offset(offset);
        let before = (self.selected_range.clone(), self.selection_reversed);
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        before != (self.selected_range.clone(), self.selection_reversed)
    }

    pub fn move_left(&mut self) -> bool {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()))
        } else {
            self.move_to(self.selected_range.start)
        }
    }

    pub fn move_right(&mut self) -> bool {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end))
        } else {
            self.move_to(self.selected_range.end)
        }
    }

    pub fn select_left(&mut self) -> bool {
        self.select_to(self.previous_boundary(self.cursor_offset()))
    }

    pub fn select_right(&mut self) -> bool {
        self.select_to(self.next_boundary(self.cursor_offset()))
    }

    pub fn select_all(&mut self) -> bool {
        let before = self.selected_range.clone();
        self.move_to(0);
        self.select_to(self.content.len());
        before != self.selected_range
    }

    pub fn move_home(&mut self) -> bool {
        self.move_to(0)
    }

    pub fn move_end(&mut self) -> bool {
        self.move_to(self.content.len())
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.content.is_empty();
        self.content.clear();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        changed
    }

    fn apply_replacement(&mut self, range: Range<usize>, new_text: &str) -> bool {
        let range = self.normalize_range(range);
        let mut content =
            String::with_capacity(self.content.len() - (range.end - range.start) + new_text.len());
        content.push_str(&self.content[..range.start]);
        content.push_str(new_text);
        content.push_str(&self.content[range.end..]);
        let changed = content != self.content;
        self.content = content;
        changed
    }

    /// Replace UTF-16 range, marked range or current selection.
    pub fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
    ) -> bool {
        let range = match range_utf16.as_ref() {
            Some(range_utf16) => self.range_from_utf16(range_utf16),
            None => self
                .marked_range
                .clone()
                .unwrap_or_else(|| self.selected_range.clone()),
        };
        let range = self.normalize_range(range);
        let changed = self.apply_replacement(range.clone(), new_text);
        let cursor = range.start + new_text.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        changed
    }

    /// Replace text and mark it as IME preedit (or clear the mark when empty).
    pub fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) -> bool {
        let range = match range_utf16.as_ref() {
            Some(range_utf16) => self.range_from_utf16(range_utf16),
            None => self
                .marked_range
                .clone()
                .unwrap_or_else(|| self.selected_range.clone()),
        };
        let range = self.normalize_range(range);
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let changed = self.apply_replacement(range.clone(), new_text);
        if new_text.is_empty() {
            self.marked_range = None;
        } else {
            self.marked_range = Some(range.start..range.start + new_text.len());
        }
        let inserted_len_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                let start = insertion_start_utf16 + selected.start.min(inserted_len_utf16);
                let end = insertion_start_utf16 + selected.end.min(inserted_len_utf16);
                self.range_from_utf16(&(start.min(end)..end.max(start)))
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        changed
    }

    pub fn unmark_text(&mut self) -> bool {
        self.marked_range.take().is_some()
    }

    pub fn backspace(&mut self) -> bool {
        if self.selected_range.is_empty() {
            let previous = self.previous_boundary(self.cursor_offset());
            if previous == self.cursor_offset() {
                return false;
            }
            self.select_to(previous);
        }
        self.replace_text_in_range(None, "")
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if next == self.cursor_offset() {
                return false;
            }
            self.select_to(next);
        }
        self.replace_text_in_range(None, "")
    }
}

/// GPUI search input entity implementing `EntityInputHandler` for IME support.
pub struct SearchInput {
    focus_handle: FocusHandle,
    core: SearchCore,
    placeholder: SharedString,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    last_scroll_x: Cell<Pixels>,
}

impl EventEmitter<SearchInputChanged> for SearchInput {}

impl SearchInput {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            core: SearchCore::new(),
            placeholder: placeholder.into(),
            last_layout: None,
            last_bounds: None,
            last_scroll_x: Cell::new(px(0.)),
        }
    }

    pub fn handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn content(&self) -> &str {
        self.core.content()
    }

    /// Replace the field contents programmatically (for prefilled form
    /// fields) and notify listeners/renderers.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let changed = self.core.clear();
        let inserted = self.core.replace_text_in_range(None, text);
        if changed || inserted {
            cx.emit(SearchInputChanged);
            cx.notify();
        }
    }

    fn emit_if_changed(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            cx.emit(SearchInputChanged);
        }
    }

    fn not_input_changed(&self, window: &mut Window) {
        window.notify_text_input_changed(&self.focus_handle);
    }

    fn not_selection_changed(&self, window: &mut Window) {
        window.notify_text_selection_changed(&self.focus_handle);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.core.move_left();
        if changed {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.core.move_right();
        if changed {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.core.select_left();
        if changed {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.core.select_right();
        if changed {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.core.select_all();
        if changed {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.is_empty() {
            cx.propagate();
            return;
        }
        let changed = self.core.move_home();
        if changed {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.is_empty() {
            cx.propagate();
            return;
        }
        let changed = self.core.move_end();
        if changed {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.core.backspace();
        self.not_input_changed(window);
        self.not_selection_changed(window);
        self.emit_if_changed(changed, cx);
        cx.notify();
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.core.delete_forward();
        self.not_input_changed(window);
        self.not_selection_changed(window);
        self.emit_if_changed(changed, cx);
        cx.notify();
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let sanitized = text.replace(['\r', '\n', '\t'], " ");
            self.replace_text_in_range(None, &sanitized, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.core.selected_text().map(str::to_owned) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.core.selected_text().map(str::to_owned) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.request_virtual_keyboard();
        window.focus(&self.focus_handle, cx);
        let offset = self.index_for_mouse_position(event.position);
        if self.core.move_to(offset) {
            self.not_selection_changed(window);
            cx.notify();
        }
    }

    fn on_clear_click(
        &mut self,
        _: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.core.clear();
        self.not_input_changed(window);
        self.not_selection_changed(window);
        window.focus(&self.focus_handle, cx);
        self.emit_if_changed(changed, cx);
        cx.notify();
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.core.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.core.byte_len();
        }
        self.core.normalize_offset(
            line.closest_index_for_x(position.x - bounds.left() + self.last_scroll_x.get()),
        )
    }
}

impl EntityInputHandler for SearchInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        Some(self.core.text_for_range(range_utf16, actual_range))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.core.range_to_utf16(&self.core.selected_range),
            reversed: self.core.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.core.range_from_utf16(&range_utf16);
        self.core.selected_range = range;
        self.core.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.core.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.core
            .marked_range
            .as_ref()
            .map(|range| self.core.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.unmark_text() {
            tracing::debug!(event = "search_input_unmark");
            window.notify_text_input_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_mark = self.core.marked_range.is_some();
        let changed = self.core.replace_text_in_range(range_utf16, new_text);
        window.notify_text_input_changed(&self.focus_handle);
        window.notify_text_selection_changed(&self.focus_handle);
        tracing::debug!(
            event = "search_input_commit",
            had_mark,
            chars = self.core.content.chars().count(),
            changed
        );
        self.emit_if_changed(changed, cx);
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
        let changed = self.core.replace_and_mark_text_in_range(
            range_utf16,
            new_text,
            new_selected_range_utf16,
        );
        window.notify_text_input_changed(&self.focus_handle);
        window.notify_text_selection_changed(&self.focus_handle);
        if new_text.is_empty() {
            tracing::debug!(
                event = "search_input_unmark",
                chars = self.core.content.chars().count()
            );
        } else {
            tracing::debug!(
                event = "search_input_mark",
                marked_chars = new_text.chars().count(),
                chars = self.core.content.chars().count()
            );
        }
        self.emit_if_changed(changed, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text.as_ref() != self.core.content.as_str() {
            return None;
        }
        let range = self.core.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text.as_ref() != self.core.content.as_str() {
            return None;
        }
        let utf8_index = last_layout.closest_index_for_x(line_point.x);
        Some(self.core.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<SearchInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<gpui::PaintQuad>,
    selection: Option<gpui::PaintQuad>,
    scroll_x: Pixels,
}

const INPUT_SCROLL_MARGIN: f32 = 6.;

/// Keep the caret visible in a single-line field by scrolling horizontally
/// only when it would leave the padded viewport; otherwise preserve offset.
fn scroll_offset(
    previous: Pixels,
    cursor_x: Pixels,
    content_width: Pixels,
    viewport_width: Pixels,
    margin: Pixels,
) -> Pixels {
    if content_width <= viewport_width || viewport_width <= px(0.) {
        return px(0.);
    }
    let max_scroll = (content_width - viewport_width + margin).max(px(0.));
    let right_limit = viewport_width - margin;
    let desired = if cursor_x < previous + margin {
        cursor_x - margin
    } else if cursor_x > previous + right_limit {
        cursor_x - right_limit
    } else {
        previous
    };
    desired.clamp(px(0.), max_scroll)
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
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.core.content.clone();
        let has_content = !content.is_empty();
        let selected_range = input.core.selected_range.clone();
        let cursor = input.core.cursor_offset();
        let style = window.text_style();

        let (display_text, text_color): (SharedString, gpui::Hsla) = if has_content {
            (content.into(), style.color)
        } else {
            (input.placeholder.clone(), rgb(INPUT_FAINT).into())
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.core.marked_range.as_ref()
            && has_content
        {
            let mark_start = marked_range.start.min(display_text.len());
            let mark_end = marked_range.end.min(display_text.len()).max(mark_start);
            vec![
                TextRun {
                    len: mark_start,
                    ..run.clone()
                },
                TextRun {
                    len: mark_end - mark_start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.5),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - mark_end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let display_len = display_text.len();
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_x = line.x_for_index(cursor.min(display_len));
        let previous_scroll = input.last_scroll_x.get();
        let scroll_x = scroll_offset(
            previous_scroll,
            cursor_x,
            line.width(),
            bounds.size.width,
            px(INPUT_SCROLL_MARGIN),
        );
        let (selection, cursor) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_x - scroll_x, bounds.top()),
                        size(px(1.5), bounds.bottom() - bounds.top()),
                    ),
                    rgb(INPUT_ACCENT),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected_range.start.min(display_len))
                                - scroll_x,
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected_range.end.min(display_len))
                                - scroll_x,
                            bounds.bottom(),
                        ),
                    ),
                    rgba(0xffb86c55),
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            cursor,
            selection,
            scroll_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection);
        }
        let Some(line) = prepaint.line.take() else {
            return;
        };
        let scroll_x = prepaint.scroll_x;
        if line
            .paint(
                point(bounds.left() - scroll_x, bounds.top()),
                window.line_height(),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            )
            .is_err()
        {
            tracing::debug!(event = "search_input_paint_failed");
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.last_scroll_x.set(scroll_x);
        });
    }
}

impl Focusable for SearchInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SearchInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_text = !self.core.is_empty();
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .w_full()
            .h_full()
            .overflow_hidden()
            .key_context("SearchInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .line_height(px(20.))
            .text_size(px(13.))
            .text_color(rgb(INPUT_FG))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .child(TextElement { input: cx.entity() }),
            )
            .when(has_text, |this| {
                this.child(
                    div()
                        .id("search-clear")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(22.))
                        .h(px(22.))
                        .rounded(px(4.))
                        .cursor(CursorStyle::PointingHand)
                        .hover(|style| style.bg(rgba(0xffffff12)))
                        .on_click(cx.listener(Self::on_clear_click))
                        .child(
                            svg()
                                .data(CLOSE_SVG)
                                .w(px(16.))
                                .h(px(16.))
                                .text_color(rgb(INPUT_DIM)),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_offset_keeps_caret_visible_and_preserves_stable_offset() {
        let margin = px(6.);
        // Content fits: never scroll.
        assert_eq!(
            scroll_offset(px(0.), px(80.), px(80.), px(100.), margin),
            px(0.)
        );
        // Caret at end scrolls so it sits inside the right margin.
        let at_end = scroll_offset(px(0.), px(200.), px(200.), px(100.), margin);
        assert_eq!(at_end, px(106.));
        // Caret moving within the visible window preserves the scroll offset.
        assert_eq!(
            scroll_offset(at_end, px(150.), px(200.), px(100.), margin),
            at_end
        );
        // Caret moved back to the start scrolls back to zero.
        assert_eq!(
            scroll_offset(at_end, px(0.), px(200.), px(100.), margin),
            px(0.)
        );
        // Caret near the left edge scrolls left to reveal the margin.
        assert_eq!(
            scroll_offset(px(80.), px(10.), px(300.), px(100.), margin),
            px(4.)
        );
    }

    fn core_with(text: &str) -> SearchCore {
        let mut core = SearchCore::new();
        core.replace_text_in_range(None, text);
        core
    }

    #[test]
    fn utf16_boundaries_round_trip_with_cjk_and_emoji() {
        let core = core_with("a😀中b");
        assert_eq!(core.byte_len(), 1 + 4 + 3 + 1);
        assert_eq!(core.offset_to_utf16(0), 0);
        assert_eq!(core.offset_to_utf16(1), 1);
        assert_eq!(core.offset_to_utf16(5), 3);
        assert_eq!(core.offset_to_utf16(8), 4);
        assert_eq!(core.offset_to_utf16(9), 5);
        assert_eq!(core.offset_from_utf16(0), 0);
        assert_eq!(core.offset_from_utf16(1), 1);
        assert_eq!(core.offset_from_utf16(3), 5);
        // An offset inside the surrogate pair snaps back to a char boundary.
        assert_eq!(core.offset_from_utf16(2), 1);
        assert_eq!(core.offset_from_utf16(4), 8);
        assert_eq!(core.offset_from_utf16(5), 9);
        assert_eq!(core.offset_from_utf16(99), 9);

        let mut actual = None;
        assert_eq!(core.text_for_range(1..3, &mut actual), "😀");
        assert_eq!(actual, Some(1..3));
        assert_eq!(core.text_for_range(3..4, &mut actual), "中");
        assert_eq!(actual, Some(3..4));
    }

    #[test]
    fn core_debug_redacts_query_content() {
        let core = core_with("SECRET_QUERY_MARKER 中文");
        let rendered = format!("{core:?}");
        assert!(!rendered.contains("SECRET_QUERY_MARKER"));
        assert!(!rendered.contains("中文"));
        assert!(rendered.contains("content_chars: 22"));
    }

    #[test]
    fn selection_editing_and_cursor_movement_respects_graphemes() {
        let mut core = core_with("ab 你好");
        assert!(core.move_left());
        assert_eq!(core.cursor_offset(), "ab 你".len());
        core.move_home();
        assert_eq!(core.cursor_offset(), 0);
        core.select_right();
        assert_eq!(core.selected_text(), Some("a"));
        core.move_right();
        assert_eq!(core.selected_range(), &(1..1));
        core.select_all();
        assert_eq!(core.selected_text(), Some("ab 你好"));
        core.move_left();
        assert_eq!(core.cursor_offset(), 0);
        core.move_end();
        assert_eq!(core.cursor_offset(), core.byte_len());

        let mut combining = core_with("e\u{301}x");
        combining.move_end();
        assert!(combining.backspace());
        assert_eq!(combining.content(), "e\u{301}");
        assert!(combining.backspace());
        assert_eq!(combining.content(), "");
        assert!(!combining.backspace());
    }

    #[test]
    fn utf16_range_replacement_and_delete_forward() {
        let mut core = core_with("hello 中文 world");
        // Replace "中文" using UTF-16 offsets: "hello " is 6, 中文 occupies 2.
        assert!(core.replace_text_in_range(Some(6..8), "世界"));
        assert_eq!(core.content(), "hello 世界 world");
        assert_eq!(core.cursor_offset(), "hello 世界".len());

        core.move_home();
        assert!(core.delete_forward());
        assert_eq!(core.content(), "ello 世界 world");
        core.select_all();
        assert!(core.replace_text_in_range(None, ""));
        assert!(core.content().is_empty());
        assert_eq!(core.cursor_offset(), 0);
    }

    #[test]
    fn ime_preedit_mark_and_commit_flow() {
        let mut core = SearchCore::new();
        assert!(core.replace_and_mark_text_in_range(None, "nihao", Some(5..5)));
        assert_eq!(core.content(), "nihao");
        assert_eq!(core.marked_range(), Some(&(0..5)));
        assert_eq!(core.selected_range(), &(5..5));

        // Update preedit with a different composition selection.
        assert!(core.replace_and_mark_text_in_range(Some(0..5), "ni'hao", Some(2..4)));
        assert_eq!(core.content(), "ni'hao");
        assert_eq!(core.marked_range(), Some(&(0..6)));
        assert_eq!(core.selected_range(), &(2..4));

        // Commit replaces the marked range and clears the mark.
        assert!(core.replace_text_in_range(None, "你好"));
        assert_eq!(core.content(), "你好");
        assert!(core.marked_range().is_none());
        assert_eq!(core.selected_range(), &(6..6));
        let mut actual = None;
        assert_eq!(core.text_for_range(0..2, &mut actual), "你好");
        assert_eq!(actual, Some(0..2));
    }

    #[test]
    fn preedit_insertion_in_middle_uses_utf16_selection_offsets() {
        let mut core = core_with("ab");
        core.move_to(1);
        assert!(core.replace_and_mark_text_in_range(None, "中", Some(0..1)));
        assert_eq!(core.content(), "a中b");
        assert_eq!(core.marked_range(), Some(&(1..4)));
        assert_eq!(core.selected_range(), &(1..4));
        assert!(core.replace_text_in_range(None, "文"));
        assert_eq!(core.content(), "a文b");
        assert!(core.marked_range().is_none());
        assert_eq!(core.cursor_offset(), 4);
    }

    #[test]
    fn clear_and_unmark_and_selection_details() {
        let mut core = core_with("query");
        core.select_all();
        assert_eq!(core.selected_text(), Some("query"));
        core.move_to(2);
        assert_eq!(core.selected_text(), None);
        assert!(core.replace_and_mark_text_in_range(None, "abc", None));
        assert!(core.unmark_text());
        assert!(!core.unmark_text());
        assert!(core.clear());
        assert!(!core.clear());
        assert!(core.is_empty());
        assert_eq!(core.selected_range(), &(0..0));
    }
}

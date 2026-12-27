//! Typing text, with input methods.

use std::ops::Range;

use gpui::{
    App, Bounds, Context, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    Render, ShapedLine, SharedString, Styled, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    Window, canvas, div, fill, point, prelude::*, px, size,
};
use snipeek_platform::pasteboard;
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEvent {
    Changed,
    Submitted,
    Cancelled,
}

/// A text being typed. Shown by itself it is a line in a form; marks on pictures draw the text
/// themselves and only take the typing from here.
pub struct TextInput {
    focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    selection: Range<usize>,
    /// The end of the selection that stays put.
    anchor: usize,
    /// The part an input method is still composing.
    marked: Option<Range<usize>>,
    lines: bool,
    /// Where input methods put their candidates.
    caret: Option<Bounds<Pixels>>,
    layout: Option<(ShapedLine, Bounds<Pixels>)>,
}

impl EventEmitter<TextEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub fn new(text: impl Into<String>, cx: &mut Context<Self>) -> Self {
        let text = text.into();
        let end = text.len();
        Self {
            focus: cx.focus_handle(),
            text,
            placeholder: SharedString::default(),
            selection: end..end,
            anchor: end,
            marked: None,
            lines: false,
            caret: None,
            layout: None,
        }
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Lets Enter begin a new line. Command and Enter then finish the text.
    pub fn with_lines(mut self) -> Self {
        self.lines = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.marked = None;
        self.put_caret(self.text.len(), false, cx);
        cx.emit(TextEvent::Changed);
    }

    /// Puts another text in place without telling anyone, as when what it stands for has changed.
    pub fn show(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        if text != self.text {
            self.text = text;
            self.marked = None;
            self.put_caret(self.text.len(), false, cx);
        }
    }

    /// Puts text where the caret is, or in place of what is chosen.
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.replace(self.selection.clone(), text, cx);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.put_caret(self.text.len(), true, cx);
    }

    /// The end of the selection that moves.
    pub fn head(&self) -> usize {
        if self.anchor == self.selection.start {
            self.selection.end
        } else {
            self.selection.start
        }
    }

    pub fn put_caret(&mut self, index: usize, extend: bool, cx: &mut Context<Self>) {
        if !extend {
            self.anchor = index;
        }
        self.selection = self.anchor.min(index)..self.anchor.max(index);
        cx.notify();
    }

    /// Takes the typing for the frame being painted, with the caret at `caret`.
    pub fn listen(input: &Entity<Self>, caret: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let focus = input.update(cx, |input, _| {
            input.caret = Some(caret);
            input.focus.clone()
        });
        window.handle_input(&focus, ElementInputHandler::new(caret, input.clone()), cx);
    }

    fn replace(&mut self, range: Range<usize>, with: &str, cx: &mut Context<Self>) {
        let with = if self.lines {
            with.replace("\r\n", "\n")
        } else {
            with.replace(['\r', '\n'], " ")
        };
        self.text.replace_range(range.clone(), &with);
        self.marked = None;
        self.put_caret(range.start + with.len(), false, cx);
        cx.emit(TextEvent::Changed);
    }

    fn before(&self, index: usize, word: bool) -> usize {
        let text = &self.text[..index];
        if word {
            text.unicode_word_indices()
                .next_back()
                .map_or(0, |(start, _)| start)
        } else {
            text.grapheme_indices(true)
                .next_back()
                .map_or(0, |(start, _)| start)
        }
    }

    fn after(&self, index: usize, word: bool) -> usize {
        let text = &self.text[index..];
        let length = if word {
            text.unicode_word_indices()
                .next()
                .map(|(start, word)| start + word.len())
        } else {
            text.graphemes(true).next().map(str::len)
        };
        index + length.unwrap_or(text.len())
    }

    fn line_start(&self, index: usize) -> usize {
        self.text[..index].rfind('\n').map_or(0, |at| at + 1)
    }

    fn line_end(&self, index: usize) -> usize {
        self.text[index..]
            .find('\n')
            .map_or(self.text.len(), |at| index + at)
    }

    /// The same place in the line above or below, or the end of the text when there is none.
    fn vertical(&self, index: usize, down: bool) -> usize {
        let start = self.line_start(index);
        let column = self.text[start..index].chars().count();
        let line = if down {
            let end = self.line_end(index);
            if end == self.text.len() {
                return end;
            }
            end + 1..self.line_end(end + 1)
        } else {
            if start == 0 {
                return 0;
            }
            self.line_start(start - 1)..start - 1
        };
        let line_text = &self.text[line.clone()];
        line.start
            + line_text
                .char_indices()
                .nth(column)
                .map_or(line_text.len(), |(at, _)| at)
    }

    /// Handles the keys that are not typing. Everything else goes on to the input method.
    pub fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // While composing, every key belongs to the input method.
        if self.marked.is_some() {
            return;
        }
        let key = &event.keystroke;
        let (command, option, shift) = (
            key.modifiers.platform,
            key.modifiers.alt,
            key.modifiers.shift,
        );
        let head = self.head();
        let empty = self.selection.is_empty();
        match key.key.as_str() {
            "left" if !empty && !shift && !command && !option => {
                self.put_caret(self.selection.start, false, cx)
            }
            "right" if !empty && !shift && !command && !option => {
                self.put_caret(self.selection.end, false, cx)
            }
            "left" if command => self.put_caret(self.line_start(head), shift, cx),
            "right" if command => self.put_caret(self.line_end(head), shift, cx),
            "left" => self.put_caret(self.before(head, option), shift, cx),
            "right" => self.put_caret(self.after(head, option), shift, cx),
            "up" if self.lines => self.put_caret(self.vertical(head, false), shift, cx),
            "down" if self.lines => self.put_caret(self.vertical(head, true), shift, cx),
            "home" => self.put_caret(self.line_start(head), shift, cx),
            "end" => self.put_caret(self.line_end(head), shift, cx),
            "backspace" | "delete" => {
                let range = match (empty, key.key == "backspace") {
                    (false, _) => self.selection.clone(),
                    (true, true) if command => self.line_start(head)..head,
                    (true, true) => self.before(head, option)..head,
                    (true, false) => head..self.after(head, option),
                };
                if range.is_empty() && command {
                    // With nothing to delete here, it may mean something around the field.
                    return;
                }
                if !range.is_empty() {
                    self.replace(range, "", cx);
                }
            }
            "enter" if self.lines && !command => self.replace(self.selection.clone(), "\n", cx),
            "enter" => cx.emit(TextEvent::Submitted),
            "escape" => cx.emit(TextEvent::Cancelled),
            "a" if command => self.select_all(cx),
            // With nothing chosen here, what is around the field is meant.
            "c" | "x" if command && empty => return,
            "c" | "x" if command => {
                let copied = pasteboard::copy_text(&self.text[self.selection.clone()]).is_ok();
                if copied && key.key == "x" {
                    self.replace(self.selection.clone(), "", cx);
                }
            }
            "v" if command => {
                if let Some(pasteboard::Content::Text(text)) = pasteboard::read() {
                    self.replace(self.selection.clone(), &text, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if let Some((line, bounds)) = &self.layout {
            let index = line.closest_index_for_x(event.position.x - bounds.left());
            self.put_caret(index.min(self.text.len()), event.modifiers.shift, cx);
        }
        if event.click_count > 1 {
            self.select_all(cx);
        }
    }

    fn index_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let index = |wanted: usize| {
            let mut count = 0;
            for (at, letter) in self.text.char_indices() {
                if count >= wanted {
                    return at;
                }
                count += letter.len_utf16();
            }
            self.text.len()
        };
        index(range.start)..index(range.end)
    }

    fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let count = |end: usize| self.text[..end].encode_utf16().count();
        count(range.start)..count(range.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.index_from_utf16(&range);
        actual.replace(self.to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let reversed = self.head() < self.anchor;
        Some(UTF16Selection {
            range: self.to_utf16(&self.selection),
            reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.index_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.index_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        self.replace(range.clone(), text, cx);
        if !text.is_empty() {
            self.marked = Some(range.start..range.start + text.len());
            if let Some(selected) = selected {
                let start = self.to_utf16(&(0..range.start)).end;
                let end = self
                    .index_from_utf16(&(start + selected.end..start + selected.end))
                    .end;
                self.put_caret(end, false, cx);
            }
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let Some((line, bounds)) = &self.layout else {
            return self.caret;
        };
        let range = self.index_from_utf16(&range);
        let left = bounds.left() + line.x_for_index(range.start);
        Some(Bounds::new(
            point(left, bounds.top()),
            size(px(1.), bounds.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = cx.entity();
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click))
            .cursor_text()
            .flex_1()
            .h(px(18.))
            .overflow_hidden()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| paint(&input, bounds, window, cx),
                )
                .size_full(),
            )
    }
}

fn paint(input: &Entity<TextInput>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let theme = Theme::get(cx);
    let state = input.read(cx);
    let empty = state.text.is_empty();
    let text = if empty {
        state.placeholder.clone()
    } else {
        state.text.clone().into()
    };
    let style = window.text_style();
    let run = |len: usize, underlined: bool| TextRun {
        len,
        font: style.font(),
        color: if empty { theme.faint } else { theme.text },
        background_color: None,
        underline: underlined.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(theme.text),
            wavy: false,
        }),
        strikethrough: None,
    };
    let marked = state.marked.clone().unwrap_or(0..0);
    let runs: Vec<TextRun> = [
        run(marked.start, false),
        run(marked.len(), true),
        run(text.len() - marked.end, false),
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let line = window
        .text_system()
        .shape_line(text, font_size, &runs, None);
    let (focused, selection, head) = (
        state.focus.is_focused(window),
        state.selection.clone(),
        state.head(),
    );
    let x = |index: usize| {
        if empty {
            px(0.)
        } else {
            line.x_for_index(index)
        }
    };
    // A long text moves aside so that the caret stays in sight.
    let shift = (x(head) - bounds.size.width + px(2.)).max(px(0.));
    let origin = point(bounds.left() - shift, bounds.top());
    if focused && !selection.is_empty() {
        let (from, to) = (x(selection.start), x(selection.end));
        let area = Bounds::new(
            point(origin.x + from, bounds.top()),
            size(to - from, bounds.size.height),
        );
        window.paint_quad(fill(area, theme.selection));
    }
    let _ = line.paint(
        origin,
        bounds.size.height,
        TextAlign::Left,
        None,
        window,
        cx,
    );
    let caret = Bounds::new(
        point(origin.x + x(head), bounds.top() + px(1.)),
        size(px(1.), bounds.size.height - px(2.)),
    );
    if focused && selection.is_empty() {
        window.paint_quad(fill(caret, theme.text));
    }
    TextInput::listen(input, caret, window, cx);
    input.update(cx, |input, _| {
        input.layout = Some((line, Bounds::new(origin, bounds.size)));
    });
}

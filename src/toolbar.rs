//! The buttons that go with an editor, and where they stand.

use gpui::{
    AnyElement, App, ClickEvent, Div, Entity, Hsla, IntoElement, ParentElement, PathBuilder, Rgba,
    Stateful, Styled, Window, canvas, div, point, prelude::*, px,
};
use snipeek_core::annotation::{Color, Dash, Form, Look, Order};

use crate::editor::{self, Editor, EditorHost};
use crate::fonts::{self, Fonts};
use crate::lang::tr;
use crate::palette::Palette;
use crate::scrub::{hold, scrub};
use crate::theme::{RADIUS, Theme};
use crate::tool::{COLORS, GROUPS, Tool};
use crate::touch;
use crate::ui::{
    self, IconButton, IconName, Picture, bar_height, divider, hint_view, icon, side, small_button,
    small_side,
};

/// The buttons that every toolbar has, and the dividers between them.
pub const BUTTONS: (usize, usize) = (GROUPS.len() + 2, 1);
/// How long the way of the grip is that sets a size.
const SLIDER: f32 = 80.;
const NUMBER: f32 = 26.;
/// How wide the button with the name of a font is.
const FONT: f32 = 96.;
/// The room between two rows.
const BETWEEN: f32 = 4.;

fn name(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => tr("选择标注", "Select marks"),
        Tool::Rectangle => tr("矩形", "Rectangle"),
        Tool::Ellipse => tr("椭圆", "Ellipse"),
        Tool::Arrow => tr("箭头", "Arrow"),
        Tool::Line => tr("直线", "Line"),
        Tool::Pen => tr("画笔", "Pen"),
        Tool::Highlighter => tr("荧光笔", "Highlighter"),
        Tool::Text => tr("文字", "Text"),
        Tool::Step => tr("序号", "Step number"),
        Tool::Mosaic => tr("马赛克", "Mosaic"),
        Tool::Blur => tr("模糊", "Blur"),
        Tool::Magnifier => tr("局部放大", "Magnifier"),
        Tool::Spotlight => tr("聚光灯", "Spotlight"),
    }
}

fn picture_of(tool: Tool) -> Picture {
    let icon = match tool {
        Tool::Select => IconName::MousePointer2,
        Tool::Rectangle => IconName::Square,
        Tool::Ellipse => IconName::Circle,
        Tool::Arrow => IconName::MoveUpRight,
        Tool::Line => IconName::Slash,
        Tool::Pen => IconName::Pencil,
        Tool::Highlighter => IconName::Highlighter,
        Tool::Text => IconName::Type,
        Tool::Step => IconName::ListOrdered,
        Tool::Mosaic => return Picture::Mosaic,
        Tool::Blur => IconName::Droplet,
        Tool::Magnifier => IconName::ZoomIn,
        Tool::Spotlight => return Picture::Spotlight,
    };
    icon.into()
}

/// What the size of a tool is a size of.
fn size_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Text => tr("字号", "Text size"),
        Tool::Step | Tool::Magnifier => tr("大小", "Size"),
        Tool::Mosaic => tr("颗粒大小", "Block size"),
        Tool::Blur => tr("模糊程度", "Blur strength"),
        Tool::Spotlight => tr("压暗程度", "Dimming"),
        _ => tr("粗细", "Thickness"),
    }
}

/// How wide the grip is by which the toolbar is dragged.
const fn grip_width(roomy: bool) -> f32 {
    if roomy { 26. } else { 14. }
}

/// How wide a toolbar is that has some buttons and dividers more than every other.
pub fn width(buttons: usize, dividers: usize, roomy: bool) -> f32 {
    let (all, between) = (BUTTONS.0 + buttons, BUTTONS.1 + dividers);
    ui::bar_width(all, between, roomy) + grip_width(roomy) + 2.
}

/// What a toolbar is dragged by. It comes first in it.
pub fn grip<H: EditorHost>(host: &Entity<H>, cx: &App) -> impl IntoElement {
    let theme = Theme::get(cx);
    let roomy = touch::now_roomy();
    let host = host.clone();
    let held = hold("bar-grip", move |at, moment, _, window, cx| {
        host.update(cx, |host, cx| host.drag_bar(at, moment, window, cx));
    });
    div()
        .id("grip")
        .relative()
        .w(px(grip_width(roomy)))
        .h(px(side(roomy)))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .text_color(theme.faint)
        .hover(|style| style.text_color(theme.text))
        .cursor_grab()
        .child(icon(IconName::GripVertical, if roomy { 18. } else { 14. }))
        // It reaches to the edges of the toolbar, as it is easier to hit.
        .child(
            held.absolute()
                .left(px(-3.))
                .top(px(-3.))
                .w(px(grip_width(roomy) + 4.))
                .h(px(side(roomy) + 6.)),
        )
        .tooltip(|_, cx| hint_view(tr("拖动工具栏", "Move toolbar").into(), "".into(), cx))
}

/// The grip and the row of tools, followed by undo and redo.
pub fn tools<H: EditorHost>(editor: &Editor, host: &Entity<H>, cx: &App) -> Div {
    let current = editor.tool();
    let (can_undo, can_redo) = (editor.document.can_undo(), editor.document.can_redo());
    let button = |(index, group): (usize, &'static [Tool])| {
        let host = host.clone();
        let tool = editor.tool_of(group);
        let is_current = current == Some(tool);
        let button = IconButton::new(("tool", index), picture_of(tool), name(tool))
            .keys(tool.key().to_uppercase())
            .chosen(is_current)
            .on_click(move |_, window, cx| {
                let next = (!is_current).then_some(tool);
                host.update(cx, |host, cx| host.editor().set_tool(next, window, cx));
            });
        let theme = Theme::get(cx);
        let color = if is_current {
            theme.chosen
        } else {
            theme.muted
        };
        div()
            .relative()
            .child(button)
            .when(group.len() > 1, |place| place.child(corner(color)))
    };
    let step =
        |id: &'static str, icon: IconName, hint, keys: &'static str, enabled: bool, redo: bool| {
            let host = host.clone();
            IconButton::new(id, icon, hint)
                .keys(keys)
                .disabled(!enabled)
                .on_click(move |_, _, cx| {
                    host.update(cx, |host, cx| host.editor().step_back(redo, cx));
                })
        };
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .child(grip(host, cx))
        .children(GROUPS.into_iter().enumerate().map(button))
        .child(divider(cx))
        .child(step(
            "undo",
            IconName::Undo2,
            tr("撤销", "Undo"),
            "⌘Z",
            can_undo,
            false,
        ))
        .child(step(
            "redo",
            IconName::Redo2,
            tr("重做", "Redo"),
            "⇧⌘Z",
            can_redo,
            true,
        ))
}

/// Shows that there are more tools behind a button.
fn corner(color: Hsla) -> impl IntoElement {
    let paint = move |bounds: gpui::Bounds<gpui::Pixels>, _, window: &mut Window, _: &mut App| {
        let (left, top) = (bounds.left(), bounds.top());
        let (right, bottom) = (bounds.right(), bounds.bottom());
        let mut path = PathBuilder::fill();
        path.move_to(point(right, top));
        path.line_to(point(right, bottom));
        path.line_to(point(left, bottom));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    canvas(|_, _, _| (), paint)
        .absolute()
        .right(px(3.))
        .bottom(px(3.))
        .size(px(4.))
}

/// How far from the left of the toolbar the middle of a button is.
pub fn middle_of(index: usize, dividers: usize, roomy: bool) -> f32 {
    let (index, dividers) = (index as f32, dividers as f32);
    4. + grip_width(roomy) + 2. + index * (side(roomy) + 2.) + dividers * 11. + side(roomy) / 2.
}

/// The second row, with what can be set for the tool or the chosen mark.
pub struct Looks {
    pub row: Div,
    pub width: f32,
    /// Where in the row the button is whose panel is open.
    pub panel: f32,
}

/// A row that knows how wide it is.
struct Row {
    pieces: Vec<AnyElement>,
    width: f32,
}

impl Row {
    fn add(&mut self, piece: impl IntoElement, width: f32) {
        self.width += width + if self.pieces.is_empty() { 0. } else { 2. };
        self.pieces.push(piece.into_any_element());
    }

    fn divide(&mut self, cx: &App) {
        if !self.pieces.is_empty() {
            self.add(divider(cx), 9.);
        }
    }
}

/// The widest the second row gets.
pub fn looks_width(roomy: bool) -> f32 {
    let width = |buttons: usize, dividers: usize, rest: f32| {
        let pieces = (buttons + dividers + 2) as f32;
        let buttons = small_side(roomy) * buttons as f32;
        buttons + 9. * dividers as f32 + SLIDER + NUMBER + rest + pieces * 2. + 16.
    };
    let (colors, acts) = (COLORS.len() + 1, 4);
    let arrow = width(2 + colors + 2 + acts, 4, 0.);
    let text = width(colors + 1 + acts, 4, FONT);
    arrow.max(text)
}

/// What can be set for the current tool, or nothing when there is nothing to set.
pub fn looks<H: EditorHost>(editor: &Editor, host: &Entity<H>, cx: &App) -> Option<Looks> {
    let (tool, look) = editor.at_hand()?;
    let theme = Theme::get(cx);
    let side = small_side(touch::now_roomy());
    let alike = editor.chosen_are_alike();
    let set = |look: Look| {
        let host = host.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            host.update(cx, |host, cx| host.editor().set_look(look, true, cx));
        }
    };
    let mut row = Row {
        pieces: Vec::new(),
        width: 8.,
    };
    // The tools that share the button.
    let group = editor.tool().map(Tool::group).unwrap_or(&[]);
    if group.len() > 1 {
        for other in group {
            let host = host.clone();
            let chosen = editor.tool() == Some(*other);
            let button = small_button(
                other.id(),
                picture_of(*other).show(14.),
                name(*other),
                other.key().to_uppercase(),
                chosen,
                cx,
            )
            .on_click(move |_, window, cx| {
                host.update(cx, |host, cx| {
                    host.editor().set_tool(Some(*other), window, cx)
                });
            });
            row.add(button, side);
        }
    }
    if tool.has_form() && alike {
        row.divide(cx);
        for (form, id, round, hint) in [
            (Form::Rectangle, "form", 0., tr("矩形", "Rectangle")),
            (
                Form::Rounded,
                "rounded",
                4.,
                tr("圆角矩形", "Rounded rectangle"),
            ),
            (Form::Ellipse, "round", 6.5, tr("椭圆", "Ellipse")),
        ] {
            let chosen = look.form == form;
            let color = if chosen { theme.chosen } else { theme.text };
            let outline = div()
                .size(px(13.))
                .rounded(px(round))
                .border(px(1.5))
                .border_color(color);
            let button = small_button(id, outline, hint, "", chosen, cx)
                .on_click(set(Look { form, ..look }));
            row.add(button, side);
        }
    }
    let mut panel = 0.;
    if tool.has_font() && alike {
        row.divide(cx);
        let host = host.clone();
        let is_open = editor.fonts().is_some();
        let button = font_button(look, is_open, cx).on_click(move |_, window, cx| {
            host.update(cx, |host, cx| editor::toggle_fonts(host, window, cx));
        });
        row.add(button, FONT);
        if is_open {
            panel = row.width - 4. - FONT / 2.;
        }
    }
    if tool.sizes().is_some() && alike {
        row.divide(cx);
        row.add(slider(tool, look, host, cx), SLIDER + NUMBER);
    }
    if tool.has_color() {
        row.divide(cx);
        let same = |color: Color| color[..3] == look.color[..3];
        for (index, color) in COLORS.into_iter().enumerate() {
            let [red, green, blue, _] = color;
            let new = Look {
                color: [red, green, blue, look.color[3]],
                ..look
            };
            let button = swatch(color, same(color), cx)
                .id(("color", index))
                .on_click(set(new));
            row.add(button, side);
        }
        let own = !COLORS.into_iter().any(same);
        let picture = match own {
            true => swatch(look.color, true, cx).into_any_element(),
            false => icon(IconName::Palette, 14.).into_any_element(),
        };
        let host = host.clone();
        let button = small_button(
            "palette",
            picture,
            tr("更多颜色", "More colors"),
            "",
            editor.palette().is_some(),
            cx,
        )
        .on_click(move |_, window, cx| {
            host.update(cx, |host, cx| host.editor().toggle_palette(window, cx));
        });
        row.add(button, side);
        if editor.palette().is_some() {
            panel = row.width - 4. - side / 2.;
        }
    }
    let lines = alike && tool.has_dash();
    let heads = alike && tool.has_two_heads();
    let fill = alike && tool.has_fill();
    if lines || heads || fill {
        row.divide(cx);
    }
    if lines {
        let hint = match look.dash {
            Dash::Solid => tr("线型：实线", "Line: solid"),
            Dash::Dashed => tr("线型：虚线", "Line: dashed"),
            Dash::Dotted => tr("线型：点线", "Line: dotted"),
        };
        let dash = look.dash.next();
        let button = small_button("dash", line_of(look.dash, cx), hint, "", false, cx)
            .on_click(set(Look { dash, ..look }));
        row.add(button, side);
    }
    if heads {
        let double = !look.double;
        let button = small_button(
            "double",
            icon(IconName::MoveDiagonal, 14.),
            tr("双向箭头", "Arrowheads on both ends"),
            "",
            look.double,
            cx,
        )
        .on_click(set(Look { double, ..look }));
        row.add(button, side);
    }
    if fill {
        let hint = match tool {
            Tool::Text => tr("文字底色", "Text background"),
            _ => tr("填充", "Fill"),
        };
        let square = div()
            .size(px(12.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.text)
            .when(look.filled, |square| square.bg(theme.text));
        let filled = !look.filled;
        let button = small_button("fill", square, hint, "", false, cx)
            .on_click(set(Look { filled, ..look }));
        row.add(button, side);
    }
    if editor.has_chosen() {
        row.divide(cx);
        type Act<H> = fn(&mut Editor, &mut gpui::Context<H>);
        let acts: [(_, _, _, _, Act<H>); 4] = [
            (
                "duplicate",
                IconName::CopyPlus,
                tr("再来一个", "Duplicate"),
                "⌘D",
                |editor, cx| editor.duplicate_chosen(cx),
            ),
            (
                "front",
                IconName::BringToFront,
                tr("移到最上层", "Bring to front"),
                "]",
                |editor, cx| editor.reorder_chosen(Order::Front, cx),
            ),
            (
                "back",
                IconName::SendToBack,
                tr("移到最下层", "Send to back"),
                "[",
                |editor, cx| editor.reorder_chosen(Order::Back, cx),
            ),
            (
                "remove",
                IconName::Trash2,
                tr("删除", "Delete"),
                "⌫",
                |editor, cx| editor.remove_chosen(cx),
            ),
        ];
        for (id, picture, hint, keys, act) in acts {
            let host = host.clone();
            let button = small_button(id, icon(picture, 14.), hint, keys, false, cx)
                .on_click(move |_, _, cx| host.update(cx, |host, cx| act(host.editor(), cx)));
            row.add(button, side);
        }
    }
    if row.pieces.is_empty() {
        return None;
    }
    Some(Looks {
        width: row.width,
        panel,
        row: div().flex().items_center().gap(px(2.)).children(row.pieces),
    })
}

/// The name of the font of a text, which opens all of them.
fn font_button(look: Look, is_open: bool, cx: &App) -> Stateful<Div> {
    let theme = Theme::get(cx);
    div()
        .id("font")
        .w(px(FONT))
        .h(px(small_side(touch::now_roomy())))
        .pl(px(8.))
        .pr(px(5.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(RADIUS - 2.))
        .text_size(px(12.))
        .when(is_open, |button| button.bg(theme.track))
        .hover(|style| style.bg(theme.hover))
        .active(|style| style.bg(theme.line))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(fonts::name_of(look.font)),
        )
        .child(icon(IconName::ChevronDown, 12.).text_color(theme.muted))
        .tooltip(|_, cx| hint_view(tr("字体", "Font").into(), "".into(), cx))
}

/// Sets the size of a tool. Small sizes, where a little matters, get more of the way, but shares of
/// a hundred do not.
fn slider<H: EditorHost>(tool: Tool, look: Look, host: &Entity<H>, cx: &App) -> impl IntoElement {
    const GRIP: f32 = 12.;
    let theme = Theme::get(cx);
    let (least, most, _) = tool.sizes().unwrap_or((0., 1., 0.));
    let is_share = tool == Tool::Spotlight;
    let bend = if is_share { 1. } else { 2. };
    let part = ((look.size - least) / (most - least)).clamp(0., 1.);
    let part = part.powf(1. / bend);
    let way = SLIDER - GRIP;
    let line = |width: f32, color| {
        div()
            .absolute()
            .left(px(GRIP / 2.))
            .top(px(GRIP / 2. - 1.))
            .w(px(width))
            .h(px(2.))
            .rounded_full()
            .bg(color)
    };
    let host = host.clone();
    let track = scrub("size-track", move |spot, _, cx| {
        let part = ((spot.x * SLIDER - GRIP / 2.) / way).clamp(0., 1.);
        let size = least + (most - least) * part.powf(bend);
        // Whole and half points are enough.
        let size = if size < 8. {
            (size * 2.).round() / 2.
        } else {
            size.round()
        };
        host.update(cx, |host, cx| {
            host.editor().set_look(Look { size, ..look }, spot.done, cx)
        });
    });
    let number = match look.size.fract() {
        _ if is_share => format!("{:.0}%", look.size),
        0. => format!("{:.0}", look.size),
        _ => format!("{:.1}", look.size),
    };
    div()
        .id("size")
        .flex()
        .flex_none()
        .items_center()
        .child(
            div()
                .relative()
                .w(px(SLIDER))
                .h(px(GRIP))
                .child(line(way, theme.off))
                .child(line(way * part, theme.text))
                .child(
                    div()
                        .absolute()
                        .left(px(way * part))
                        .size(px(GRIP))
                        .rounded_full()
                        .bg(theme.text)
                        .border_2()
                        .border_color(theme.panel),
                )
                // Taller than it looks, as it is easier to hit.
                .child(
                    track
                        .absolute()
                        .left_0()
                        .top(px(-8.))
                        .w_full()
                        .h(px(GRIP + 16.)),
                ),
        )
        .child(
            div()
                .w(px(NUMBER))
                .text_center()
                .text_size(px(11.))
                .text_color(theme.muted)
                .child(number),
        )
        .tooltip(move |_, cx| hint_view(size_name(tool).into(), "- =".into(), cx))
}

fn swatch(color: Color, chosen: bool, cx: &App) -> Div {
    let theme = Theme::get(cx);
    let [red, green, blue, _] = color;
    div()
        .size(px(small_side(touch::now_roomy())))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(if chosen { 18. } else { 14. }))
                .rounded_full()
                .border_1()
                .border_color(if chosen { theme.text } else { theme.line })
                .p(px(if chosen { 2. } else { 0. }))
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .bg(rgb_of([red, green, blue, 255])),
                ),
        )
}

/// A short piece of a line, drawn the way the next one will be.
fn line_of(dash: Dash, cx: &App) -> Div {
    let (count, width, gap) = match dash {
        Dash::Solid => (1, 14., 0.),
        Dash::Dashed => (3, 4., 1.5),
        Dash::Dotted => (4, 2., 2.),
    };
    let color = Theme::get(cx).text;
    let piece = move |_| div().w(px(width)).h(px(2.)).rounded_full().bg(color);
    div()
        .flex()
        .items_center()
        .gap(px(gap))
        .children((0..count).map(piece))
}

/// Where the toolbar stands in its window, and on which side of it the rest goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    /// The size of the window.
    pub room: (f32, f32),
    /// Whether the second row is over the toolbar, and whether panels are.
    pub second_above: bool,
    pub panel_above: bool,
}

impl Stand {
    pub fn bar(&self, bar: Div) -> Div {
        bar.absolute().left(px(self.left)).top(px(self.top))
    }

    /// Puts the second row near the tool it is for, whose middle is at `middle` in the toolbar.
    pub fn second(&self, looks: &Looks, middle: f32, roomy: bool) -> (Div, f32) {
        let last = (self.left + self.width - looks.width).max(self.left);
        let left = (self.left + middle - looks.width / 2.).clamp(self.left, last);
        let left = left.min(self.room.0 - looks.width - 8.).max(8.);
        let row = div().absolute().left(px(left));
        let row = if self.second_above {
            row.bottom(px(self.room.1 - self.top + BETWEEN))
        } else {
            row.top(px(self.top + bar_height(roomy) + BETWEEN))
        };
        (row, left)
    }

    /// Puts a panel of a certain width beyond the toolbar and, when that is on the same side, the
    /// second row. `middle` is where in the window it should have its own.
    pub fn panel(&self, middle: f32, width: f32, has_second: bool, roomy: bool) -> Div {
        let last = (self.room.0 - width - 8.).max(8.);
        let left = (middle - width / 2.).clamp(8., last);
        let second = match has_second && self.second_above == self.panel_above {
            true => small_side(roomy) + 8. + BETWEEN,
            false => 0.,
        };
        let panel = div().absolute().left(px(left));
        if self.panel_above {
            panel.bottom(px(self.room.1 - self.top + BETWEEN + second))
        } else {
            panel.top(px(self.top + bar_height(roomy) + BETWEEN + second))
        }
    }
}

/// Whether a panel of a certain height goes over a toolbar whose upper edge is at `top` rather
/// than under it: where the second row is, unless there is only room on the other side.
pub fn is_panel_above(
    top: f32,
    height: f32,
    (from, to): (f32, f32),
    second_above: bool,
    roomy: bool,
) -> bool {
    let second = small_side(roomy) + 8. + BETWEEN;
    let extra = |above: bool| if above == second_above { second } else { 0. };
    let above = top - from - BETWEEN * 2. - extra(true);
    let below = to - top - bar_height(roomy) - BETWEEN * 2. - extra(false);
    match second_above {
        true => above >= height || above >= below,
        false => below < height && above > below,
    }
}

/// The second row and the open panel of an editor, on their places around the toolbar.
pub fn around<H: EditorHost>(
    editor: &Editor,
    host: &Entity<H>,
    stand: &Stand,
    roomy: bool,
    cx: &App,
) -> (Option<Div>, Option<Div>) {
    let Some(looks) = looks(editor, host, cx) else {
        return (None, None);
    };
    let current = editor
        .tool()
        .and_then(|tool| GROUPS.into_iter().position(|group| group.contains(&tool)));
    let middle = middle_of(current.unwrap_or(0), 0, roomy);
    let (place, left) = stand.second(&looks, middle, roomy);
    let middle = left + looks.panel;
    let panel = |width: f32| stand.panel(middle, width, true, roomy);
    let palette = editor.palette();
    let palette = palette.map(|palette| panel(Palette::width()).child(palette.clone()));
    let fonts = editor.fonts();
    let fonts = fonts.map(|fonts| panel(Fonts::width()).child(fonts.clone()));
    let row = place.child(ui::panel(cx).p(px(3.)).child(looks.row));
    (Some(row), palette.or(fonts))
}

pub fn rgb_of([red, green, blue, alpha]: Color) -> Rgba {
    let part = |channel: u8| f32::from(channel) / 255.;
    Rgba {
        r: part(red),
        g: part(green),
        b: part(blue),
        a: part(alpha),
    }
}

/// How high the panel of an editor is that is open.
pub fn panel_height(editor: &Editor, roomy: bool, cx: &App) -> Option<f32> {
    let palette = editor.palette();
    let palette = palette.map(|palette| palette.read(cx).height(roomy));
    palette.or_else(|| editor.fonts().map(|_| Fonts::height(roomy)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_goes_where_there_is_room_and_else_along_with_the_second_row() {
        let screen = (0., 800.);
        assert!(!is_panel_above(300., 280., screen, false, false));
        assert!(is_panel_above(600., 280., screen, false, false));
        assert!(is_panel_above(600., 280., screen, true, false));
        assert!(!is_panel_above(100., 280., screen, true, false));
        // Too little on both sides: the larger one.
        assert!(is_panel_above(300., 900., (0., 500.), false, false));
    }

    #[test]
    fn the_second_row_stays_near_its_tool_but_within_the_toolbar() {
        let stand = Stand {
            left: 100.,
            top: 50.,
            width: 500.,
            room: (1000., 700.),
            second_above: false,
            panel_above: false,
        };
        let left = |width: f32, middle: f32| {
            let looks = Looks {
                row: div(),
                width,
                panel: 0.,
            };
            stand.second(&looks, middle, false).1
        };
        assert_eq!(left(200., 250.), 250.);
        assert_eq!(left(200., 20.), 100.);
        assert_eq!(left(200., 490.), 400.);
        // Wider than the toolbar, it begins where that does, if it fits.
        assert_eq!(left(700., 20.), 100.);
        assert_eq!(left(950., 20.), 42.);
    }
}

//! The controls Snipeek is built from.

use gpui::{
    AnimationExt, AnyElement, AnyView, App, BorderStyle, Bounds, BoxShadow, ClickEvent, Context,
    Div, ElementId, FontWeight, Hsla, IntoElement, LineCap, MouseButton, ParentElement,
    PathBuilder, PathStyle, Pixels, Point, Render, RenderOnce, SharedString, Stateful,
    StrokeOptions, Styled, TitlebarOptions, Window, canvas, div, fill, hsla, point, prelude::*, px,
    quad,
};
pub use lucide_icons::Icon as IconName;

use crate::theme::{RADIUS, Theme};
use crate::{motion, touch};

const ICON_FONT: &str = "lucide";

pub fn icon(name: IconName, size: f32) -> Div {
    div()
        .font_family(ICON_FONT)
        .text_size(px(size))
        .line_height(px(size))
        .size(px(size))
        .flex_none()
        .child(SharedString::from(char::from(name).to_string()))
}

/// What shows on a button: an icon, or a picture where no icon says what it is.
#[derive(Clone, Copy)]
pub enum Picture {
    Icon(IconName),
    Mosaic,
    Spotlight,
}

impl From<IconName> for Picture {
    fn from(name: IconName) -> Self {
        Self::Icon(name)
    }
}

impl Picture {
    pub fn show(self, size: f32) -> Div {
        match self {
            Self::Icon(name) => icon(name, size),
            Self::Mosaic => mosaic(size),
            Self::Spotlight => spotlight(size),
        }
    }
}

/// How wide the lines of the icons are, on a square of 16 points, which the pictures here are
/// drawn on as well.
const STROKE: f32 = 1.35;

/// Paints on a square of 16 points that is shown in another size.
fn drawing(
    size: f32,
    paint: impl Fn(&dyn Fn(f32, f32) -> Point<Pixels>, f32, Hsla, &mut Window) + 'static,
) -> Div {
    let zoom = size / 16.;
    let picture = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let color = window.text_style().color;
            let at = |x: f32, y: f32| bounds.origin + point(px(x * zoom), px(y * zoom));
            paint(&at, zoom, color, window);
        },
    );
    div().size(px(size)).flex_none().child(picture.size_full())
}

/// A picture of which one corner has turned into blocks.
fn mosaic(size: f32) -> Div {
    const BLOCKS: [(f32, f32); 5] = [(0., 0.), (2., 0.), (1., 1.), (0., 2.), (2., 2.)];
    drawing(size, |at, zoom, color, window| {
        let mut line = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: STROKE * zoom,
            line_cap: LineCap::Round,
            ..StrokeOptions::default()
        }));
        let round = point(px(2. * zoom), px(2. * zoom));
        let turn = |line: &mut PathBuilder, from, to| {
            line.line_to(from);
            line.arc_to(round, px(0.), false, false, to);
        };
        line.move_to(at(14., 5.2));
        turn(&mut line, at(14., 4.), at(12., 2.));
        turn(&mut line, at(4., 2.), at(2., 4.));
        turn(&mut line, at(2., 12.), at(4., 14.));
        line.line_to(at(5.2, 14.));
        if let Ok(line) = line.build() {
            window.paint_path(line, color);
        }
        // Whole and half points keep the edges of the blocks sharp.
        let side = (2.5 * zoom * 2.).round() / 2.;
        let start = at(14., 14.) - point(px(side * 3.), px(side * 3.));
        for (column, row) in BLOCKS {
            let place = start + point(px(column * side), px(row * side));
            let block = Bounds::new(place, gpui::size(px(side), px(side)));
            window.paint_quad(fill(block, color));
        }
    })
}

/// A picture that is bright in the middle and dim around that.
fn spotlight(size: f32) -> Div {
    drawing(size, |at, zoom, color, window| {
        let frame = Bounds::from_corners(at(1.4, 1.4), at(14.6, 14.6));
        let mut dim = PathBuilder::fill();
        let round = |radius: f32| point(px(radius * zoom), px(radius * zoom));
        let corner = round(2.4);
        dim.move_to(at(4.4, 2.));
        for (from, to) in [
            (at(11.6, 2.), at(14., 4.4)),
            (at(14., 11.6), at(11.6, 14.)),
            (at(4.4, 14.), at(2., 11.6)),
            (at(2., 4.4), at(4.4, 2.)),
        ] {
            dim.line_to(from);
            dim.arc_to(corner, px(0.), false, true, to);
        }
        dim.close();
        // The two halves of the light.
        dim.move_to(at(4.7, 8.));
        dim.arc_to(round(3.3), px(0.), false, true, at(11.3, 8.));
        dim.arc_to(round(3.3), px(0.), false, true, at(4.7, 8.));
        dim.close();
        if let Ok(dim) = dim.build() {
            window.paint_path(dim, color.opacity(0.38));
        }
        window.paint_quad(quad(
            frame,
            px(3. * zoom),
            gpui::transparent_black(),
            px(STROKE * zoom),
            color,
            BorderStyle::Solid,
        ));
    })
}

/// The side of a square button, larger for fingers.
pub const fn side(roomy: bool) -> f32 {
    if roomy { 40. } else { 28. }
}

/// The height of a panel with one row of buttons.
pub const fn bar_height(roomy: bool) -> f32 {
    side(roomy) + 8.
}

/// The side of a button in the second row.
pub const fn small_side(roomy: bool) -> f32 {
    if roomy { 36. } else { 24. }
}

/// The most that a second row under or over the first one takes, with the gap between them.
pub const fn second_row(roomy: bool) -> f32 {
    small_side(roomy) + 16.
}

/// The width of a panel with buttons and with dividers between them.
pub fn bar_width(buttons: usize, dividers: usize, roomy: bool) -> f32 {
    let pieces = (buttons + dividers).max(1) as f32;
    buttons as f32 * side(roomy) + dividers as f32 * 9. + (pieces - 1.) * 2. + 8.
}

/// A floating surface with a hairline border.
pub fn panel(cx: &App) -> Div {
    let theme = Theme::get(cx);
    div()
        .bg(theme.panel)
        .text_color(theme.text)
        .border_1()
        .border_color(theme.line)
        .rounded(px(RADIUS + 3.))
        .shadow(vec![shadow(1., 2., 0.10), shadow(6., 18., 0.16)])
        .text_size(px(12.))
        .line_height(px(16.))
}

fn shadow(drop: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: hsla(0., 0., 0., alpha),
        offset: point(px(0.), px(drop)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The shadow of a sheet of paper in a small picture.
pub fn sheet_shadow() -> Vec<BoxShadow> {
    vec![shadow(1., 3., 0.12), shadow(6., 16., 0.18)]
}

/// The height of the bar at the top of a window, which has the buttons of the window at its left.
pub const TOP: f32 = 48.;

/// The title bar of a window that draws its own.
pub fn own_title_bar(title: &'static str) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: true,
        traffic_light_position: Some(point(px(18.), px(17.))),
    }
}

/// An empty part of the bar at the top of a window, by which the window can be moved.
pub fn top_bar() -> Div {
    div()
        .h(px(TOP))
        .flex_none()
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            // Moving the window follows the mouse, which a finger does not have.
            if touch::is_down() {
                return;
            }
            if event.click_count == 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        })
}

/// Controls in the bar at the top, by which the window does not move.
pub fn in_top_bar(controls: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(controls)
}

/// An upright hairline between groups of buttons.
pub fn divider(cx: &App) -> Div {
    div()
        .w(px(1.))
        .h(px(16.))
        .mx(px(4.))
        .flex_none()
        .bg(Theme::get(cx).line)
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A square button with a picture and a hint that names it and its key.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    picture: Picture,
    hint: SharedString,
    keys: SharedString,
    chosen: bool,
    disabled: bool,
    on_click: Option<OnClick>,
}

impl IconButton {
    pub fn new(
        id: impl Into<ElementId>,
        picture: impl Into<Picture>,
        hint: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            picture: picture.into(),
            hint: hint.into(),
            keys: SharedString::default(),
            chosen: false,
            disabled: false,
            on_click: None,
        }
    }

    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = keys.into();
        self
    }

    /// Whether it is in use, or the panel that belongs to it is open.
    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::get(cx);
        let (hint, keys) = (self.hint, self.keys);
        let roomy = touch::now_roomy();
        div()
            .id(self.id)
            .size(px(side(roomy)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS))
            .text_color(if self.disabled {
                theme.faint
            } else {
                theme.text
            })
            .when(self.chosen, |button| {
                button.bg(theme.track).text_color(theme.chosen)
            })
            .when(!self.chosen && !self.disabled, |button| {
                button
                    .hover(|style| style.bg(theme.hover))
                    .active(|style| style.bg(theme.line))
            })
            .child(self.picture.show(if roomy { 19. } else { 16. }))
            .tooltip(move |_, cx| hint_view(hint.clone(), keys.clone(), cx))
            .when_some(
                self.on_click.filter(|_| !self.disabled),
                |button, handler| button.on_click(handler),
            )
    }
}

struct Hint {
    text: SharedString,
    keys: SharedString,
}

pub fn hint_view(text: SharedString, keys: SharedString, cx: &mut App) -> AnyView {
    cx.new(|_| Hint { text, keys }).into()
}

impl Render for Hint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        // It comes up at the mouse, where it would lie over the next buttons. Small windows have
        // no room for it anywhere else.
        let is_roomy = window.viewport_size().height > px(200.);
        let hint = div()
            .flex()
            .gap(px(8.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(RADIUS))
            .bg(theme.strong)
            .text_color(theme.on_strong)
            .text_size(px(11.))
            .line_height(px(16.))
            .child(self.text.clone())
            .when(!self.keys.is_empty(), |hint| {
                hint.child(div().opacity(0.6).child(self.keys.clone()))
            });
        div()
            .when(is_roomy, |around| around.py(px(22.)))
            .child(hint)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Plain,
    Strong,
    Danger,
}

/// A button of the second row, smaller than those of the first.
pub fn small_button(
    id: impl Into<ElementId>,
    picture: impl IntoElement,
    hint: impl Into<SharedString>,
    keys: impl Into<SharedString>,
    chosen: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = Theme::get(cx);
    let (hint, keys) = (hint.into(), keys.into());
    div()
        .id(id)
        .size(px(small_side(touch::now_roomy())))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS - 2.))
        .when(chosen, |button| {
            button.bg(theme.track).text_color(theme.chosen)
        })
        .when(!chosen, |button| {
            button
                .hover(|style| style.bg(theme.hover))
                .active(|style| style.bg(theme.line))
        })
        .child(picture)
        .tooltip(move |_, cx| hint_view(hint.clone(), keys.clone(), cx))
}

/// A line of a menu: a picture, what it does and its keys.
pub fn menu_row(
    id: &'static str,
    picture: IconName,
    label: impl Into<SharedString>,
    keys: &'static str,
    chosen: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = Theme::get(cx);
    div()
        .id(id)
        .h(px(menu_row_height(touch::now_roomy())))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(RADIUS - 1.))
        .text_size(px(13.))
        .hover(|style| style.bg(theme.hover))
        .active(|style| style.bg(theme.line))
        .child(icon(picture, 15.).text_color(theme.muted))
        .child(div().flex_1().child(label.into()))
        .when(chosen, |row| row.child(icon(IconName::Check, 14.)))
        .child(div().text_color(theme.faint).child(keys))
}

pub const fn menu_row_height(roomy: bool) -> f32 {
    if roomy { 42. } else { 30. }
}

pub fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    weight: Weight,
    cx: &App,
) -> Stateful<Div> {
    let theme = Theme::get(cx);
    let (background, text, border): (Hsla, Hsla, Hsla) = match weight {
        Weight::Plain => (theme.panel, theme.text, theme.line),
        Weight::Strong => (theme.strong, theme.on_strong, theme.strong),
        Weight::Danger => (theme.panel, theme.danger, theme.line),
    };
    div()
        .id(id)
        .h(px(if touch::now_roomy() { 38. } else { 28. }))
        .px(px(12.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(border)
        .bg(background)
        .text_color(text)
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(12.))
        .hover(move |style| match weight {
            Weight::Strong => style.opacity(0.88),
            _ => style.bg(theme.hover),
        })
        .active(move |style| match weight {
            Weight::Strong => style.opacity(0.76),
            _ => style.bg(theme.line),
        })
        .child(label.into())
}

/// A row of pictures of which one holds. What marks it slides between them.
pub fn segments<T: Copy + PartialEq + 'static>(
    id: &'static str,
    choices: impl IntoIterator<Item = (T, IconName, SharedString)>,
    chosen: T,
    choose: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let theme = Theme::get(cx);
    let (width, height) = if touch::now_roomy() {
        (44., 36.)
    } else {
        (30., 26.)
    };
    let choices: Vec<_> = choices.into_iter().collect();
    let index = choices.iter().position(|(value, ..)| *value == chosen);
    let mark = index.map(|index| {
        div()
            .absolute()
            .top_0()
            .w(px(width))
            .h(px(height))
            .rounded(px(RADIUS))
            .bg(theme.raised)
            .shadow(vec![shadow(1., 2., 0.12)])
            .with_spring(
                ElementId::from((id, 1000usize)),
                motion::slide().to(px(index as f32 * width)),
                |mark, left| mark.left(left),
            )
    });
    let pictures = choices
        .into_iter()
        .enumerate()
        .map(|(at, (value, picture, hint))| {
            let choose = choose.clone();
            div()
                .id((id, at))
                .relative()
                .w(px(width))
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .text_color(if Some(at) == index {
                    theme.text
                } else {
                    theme.muted
                })
                .hover(|style| style.text_color(theme.text))
                .tooltip(move |_, cx| hint_view(hint.clone(), SharedString::default(), cx))
                .on_click(move |_, window, cx| choose(value, window, cx))
                .child(icon(picture, 15.))
        });
    div()
        .relative()
        .flex()
        .flex_none()
        .rounded(px(RADIUS))
        .bg(theme.track)
        .children(mark)
        .children(pictures)
        .into_any_element()
}

/// Keys, each drawn like the cap on the keyboard.
pub fn key_caps(caps: Vec<String>, cx: &App) -> Div {
    let theme = Theme::get(cx);
    let caps = caps.into_iter().map(|cap| {
        div()
            .min_w(px(22.))
            .h(px(22.))
            .px(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS - 1.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.sunken)
            .text_size(px(12.))
            .line_height(px(16.))
            .child(cap)
    });
    div().flex().gap(px(3.)).children(caps)
}

/// Shows whether something is on. The row it stands in takes the clicks, as it is easier to hit.
pub fn switch(id: &'static str, on: bool, cx: &App) -> Div {
    let theme = Theme::get(cx);
    let part = if on { 1. } else { 0. };
    let knob = |color: Hsla| div().size_full().absolute().rounded_full().bg(color);
    div()
        .relative()
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .rounded_full()
        .bg(theme.off)
        .child(
            div()
                .absolute()
                .size_full()
                .rounded_full()
                .bg(theme.strong)
                .with_spring(
                    ElementId::from((id, 1usize)),
                    motion::slide().with_epsilon(0.01).to(part),
                    |track, part| track.opacity(part.clamp(0., 1.)),
                ),
        )
        .child(
            div()
                .absolute()
                .top(px(2.))
                .size(px(16.))
                .rounded_full()
                .shadow(vec![shadow(1., 2., 0.2)])
                .child(knob(gpui::white()))
                .child(knob(theme.on_strong).with_spring(
                    ElementId::from((id, 2usize)),
                    motion::slide().with_epsilon(0.01).to(part),
                    |knob, part| knob.opacity(part.clamp(0., 1.)),
                ))
                .with_spring(
                    ElementId::from((id, 3usize)),
                    motion::slide().to(px(2. + part * 16.)),
                    |knob, left| knob.left(left),
                ),
        )
}

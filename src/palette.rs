//! Mixing a color, or taking one from the picture.

use gpui::{
    App, AppContext, Context, Div, Entity, EventEmitter, Focusable, IntoElement, ParentElement,
    Render, Rgba, SharedString, Styled, Subscription, Window, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};
use snipeek_core::annotation::Color;
use snipeek_core::color::{ColorFormat, from_hsv, parse, to_hsv};

use crate::lang::tr;
use crate::scrub::scrub;
use crate::text_input::{TextEvent, TextInput};
use crate::theme::{RADIUS, Theme};
use crate::toolbar::rgb_of;
use crate::touch;
use crate::ui::{self, IconButton, IconName};

/// How wide what is in it is, and how large the field for the shades of a hue.
const WIDTH: f32 = 208.;
const FIELD: f32 = 124.;
const PADDING: f32 = 12.;
/// How many of the last colors are kept.
pub const KEPT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaletteEvent {
    /// The color, and whether it stays, or is only passed on the way to another.
    Changed(Color, bool),
    /// The next click in the picture chooses the color.
    PickFromPicture,
}

pub struct Palette {
    /// Kept apart from the color, as a gray does not tell its hue.
    hue: f32,
    saturation: f32,
    value: f32,
    opacity: Option<f32>,
    hex: Entity<TextInput>,
    kept: Vec<Color>,
    _typed: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(color: Color, has_opacity: bool, kept: Vec<Color>, cx: &mut Context<Self>) -> Self {
        let (hue, saturation, value) = to_hsv([color[0], color[1], color[2]]);
        let hex = cx.new(|cx| TextInput::new(hex_of(color), cx));
        let typed = cx.subscribe(&hex, |this, hex, event, cx| match event {
            TextEvent::Changed => {
                let text = hex.read(cx).text().trim().to_owned();
                // The sign in front may be left out.
                let color = parse(&text).or_else(|| parse(&format!("#{text}")));
                if let Some(color) = color.filter(|_| text.len() >= 6) {
                    (this.hue, this.saturation, this.value) = to_hsv(color);
                    this.tell(true, cx);
                }
            }
            TextEvent::Submitted | TextEvent::Cancelled => this.show_hex(cx),
        });
        Self {
            hue,
            saturation,
            value,
            opacity: has_opacity.then(|| f32::from(color[3]) / 255.),
            hex,
            kept,
            _typed: typed,
        }
    }

    /// The height it takes with its padding.
    pub fn height(&self, roomy: bool) -> f32 {
        let bars = if self.opacity.is_some() { 2. } else { 1. };
        let kept = if self.kept.is_empty() {
            0.
        } else {
            KEPT_SIDE + 12.
        };
        let button = if roomy { 40. } else { 28. };
        PADDING * 2. + 2. + FIELD + (bar(roomy) + 12.) * bars + 12. + button + kept
    }

    pub const fn width() -> f32 {
        WIDTH + PADDING * 2. + 2.
    }

    pub fn color(&self) -> Color {
        let [red, green, blue] = from_hsv(self.hue, self.saturation, self.value);
        let opacity = (self.opacity.unwrap_or(1.) * 255.).round() as u8;
        [red, green, blue, opacity]
    }

    /// Follows a color that was chosen elsewhere.
    pub fn set(&mut self, color: Color, cx: &mut Context<Self>) {
        if color == self.color() {
            return;
        }
        let (hue, saturation, value) = to_hsv([color[0], color[1], color[2]]);
        if saturation > 0. {
            self.hue = hue;
        }
        (self.saturation, self.value) = (saturation, value);
        self.opacity = self.opacity.map(|_| f32::from(color[3]) / 255.);
        self.show_hex(cx);
        cx.notify();
    }

    fn show_hex(&mut self, cx: &mut Context<Self>) {
        let text = hex_of(self.color());
        self.hex.update(cx, |hex, cx| hex.show(text, cx));
    }

    fn tell(&mut self, done: bool, cx: &mut Context<Self>) {
        cx.emit(PaletteEvent::Changed(self.color(), done));
        cx.notify();
    }

    /// Whether the keyboard types into the field for the color.
    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.hex.focus_handle(cx).is_focused(window)
    }
}

const KEPT_SIDE: f32 = 20.;

/// The height of a bar that is drawn on.
fn bar(roomy: bool) -> f32 {
    if roomy { 24. } else { 12. }
}

fn hex_of([red, green, blue, _]: Color) -> String {
    ColorFormat::Hex.write([red, green, blue])
}

/// A round grip that shows on every color.
fn grip(left: f32, top: f32, color: Rgba) -> Div {
    const SIDE: f32 = 14.;
    div()
        .absolute()
        .left(px(left - SIDE / 2.))
        .top(px(top - SIDE / 2.))
        .size(px(SIDE))
        .rounded_full()
        .border_2()
        .border_color(gpui::white())
        .shadow(ui::sheet_shadow())
        .bg(color)
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let roomy = touch::now_roomy();
        let color = self.color();
        let solid = rgb_of([color[0], color[1], color[2], 255]);
        let pure = |hue: f32| {
            let [red, green, blue] = from_hsv(hue, 1., 1.);
            rgb_of([red, green, blue, 255])
        };
        let height = bar(roomy);
        let across = |angle, from: Rgba, to: Rgba| {
            linear_gradient(
                angle,
                linear_color_stop(from, 0.),
                linear_color_stop(to, 1.),
            )
        };
        let clear = |color: Rgba| Rgba { a: 0., ..color };
        let (white, black) = (rgb_of([255; 4]), rgb_of([0, 0, 0, 255]));
        let shades =
            |layer: gpui::Background| div().absolute().size_full().rounded(px(RADIUS)).bg(layer);
        let view = cx.entity();
        let shade = div()
            .relative()
            .w(px(WIDTH))
            .h(px(FIELD))
            .child(shades(across(90., white, pure(self.hue))))
            .child(shades(across(180., clear(black), black)))
            .child(grip(
                self.saturation * WIDTH,
                (1. - self.value) * FIELD,
                solid,
            ))
            .child(
                scrub("shade", move |spot, _, cx| {
                    view.update(cx, |this, cx| {
                        (this.saturation, this.value) = (spot.x, 1. - spot.y);
                        this.show_hex(cx);
                        this.tell(spot.done, cx);
                    })
                })
                .absolute()
                .size_full(),
            );
        // Gradients go from one color to one other, so the hues are put together from six.
        let sixths = (0..6).map(|index| {
            let (from, to) = (pure(index as f32 * 60.), pure(index as f32 * 60. + 60.));
            div()
                .flex_1()
                .h_full()
                .bg(across(90., from, to))
                .when(index == 0, |part| part.rounded_l_full())
                .when(index == 5, |part| part.rounded_r_full())
        });
        let view = cx.entity();
        let hues = div()
            .relative()
            .w(px(WIDTH))
            .h(px(height))
            .child(div().absolute().size_full().flex().children(sixths))
            .child(grip(self.hue / 360. * WIDTH, height / 2., pure(self.hue)))
            .child(
                scrub("hue", move |spot, _, cx| {
                    view.update(cx, |this, cx| {
                        // The far end is red again, but the grip stays there.
                        this.hue = spot.x * 359.9;
                        this.show_hex(cx);
                        this.tell(spot.done, cx);
                    })
                })
                .absolute()
                .size_full(),
            );
        let view = cx.entity();
        let opacities = self.opacity.map(|opacity| {
            div()
                .relative()
                .w(px(WIDTH))
                .h(px(height))
                .rounded_full()
                .bg(theme.track)
                .child(div().absolute().size_full().rounded_full().bg(across(
                    90.,
                    clear(solid),
                    solid,
                )))
                .child(grip(opacity * WIDTH, height / 2., solid))
                .child(
                    scrub("opacity", move |spot, _, cx| {
                        view.update(cx, |this, cx| {
                            // A mark that cannot be seen could not be found again.
                            this.opacity = Some(spot.x.max(0.05));
                            this.tell(spot.done, cx);
                        })
                    })
                    .absolute()
                    .size_full(),
                )
        });
        let share = self.opacity.map(|opacity| {
            div()
                .w(px(36.))
                .flex_none()
                .text_right()
                .text_color(theme.muted)
                .child(format!("{:.0}%", opacity * 100.))
        });
        let field = div()
            .flex_1()
            .h_full()
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(RADIUS))
            .bg(theme.track)
            .child(self.hex.clone());
        let row = div()
            .h(px(if roomy { 40. } else { 28. }))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                IconButton::new(
                    "from-picture",
                    IconName::Pipette,
                    tr("从图片取色", "Pick from picture"),
                )
                .keys("I")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::PickFromPicture))),
            )
            .child(field)
            .children(share);
        let kept = self.kept.iter().take(KEPT).enumerate();
        let kept: Vec<_> = kept
            .map(|(index, color)| {
                let color = *color;
                let name = SharedString::from(hex_of(color));
                div()
                    .id(("kept", index))
                    .size(px(KEPT_SIDE))
                    .rounded_full()
                    .border_1()
                    .border_color(theme.line)
                    .bg(rgb_of(color))
                    .tooltip(move |_, cx| ui::hint_view(name.clone(), SharedString::default(), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set(color, cx);
                        this.tell(true, cx);
                    }))
            })
            .collect();
        ui::panel(cx)
            .w(px(Self::width()))
            .p(px(PADDING))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(shade)
            .child(hues)
            .children(opacities)
            .child(row)
            .when(!kept.is_empty(), |panel| {
                panel.child(div().flex().gap(px(6.)).children(kept))
            })
    }
}

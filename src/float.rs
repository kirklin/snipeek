//! Small windows without a frame that stay over all others.

use gpui::{
    App, AppContext, Bounds, Context, Hsla, IntoElement, Render, Styled, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, point,
    prelude::*, px, rgba, size,
};
use snipeek_core::{Point, Rect, layout};
use snipeek_platform::panel;

use crate::touch;
use crate::ui::{bar_height, second_row};

/// How far outside of its area a border reaches.
const BORDER: f32 = 3.;
/// The room around controls that their shadow needs.
pub const MARGIN: f32 = 14.;

/// Opens a frameless window over all others, at a place given from the top left of the main
/// display.
pub fn floating<V: Render + 'static>(
    frame: Rect,
    shadow: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> gpui::Entity<V>,
) -> anyhow::Result<gpui::WindowHandle<V>> {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(frame.x), px(frame.y)),
                size(px(frame.width), px(frame.height)),
            ))),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            inactive_frame_interval: None,
            ..Default::default()
        },
        move |window, cx| {
            if let Err(error) = panel::make_floating(window, frame, shadow) {
                eprintln!("a floating window is out of place: {error:#}");
            }
            touch::listen(window, cx);
            touch::set_roomy(touch::is_recent(), window);
            build(window, cx)
        },
    )
}

/// Moves and resizes a window. GPUI hears of a new size through a callback that fails while the
/// window is being updated, which is whenever this is called, so it is told here.
pub fn place(window: &mut Window, frame: Rect, cx: &mut App) {
    if let Err(error) = panel::move_to(window, frame) {
        eprintln!("a floating window cannot be moved: {error:#}");
    }
    let size = window.viewport_size();
    if size.width != px(frame.width) || size.height != px(frame.height) {
        window.bounds_changed(cx);
    }
}

/// The part of the display with `point` that the menu bar and the Dock leave free.
pub fn free_space(point: Point) -> Rect {
    let displays = panel::displays().unwrap_or_default();
    let found = displays
        .iter()
        .find(|(whole, _)| whole.contains(point))
        .or(displays.first());
    found.map_or(Rect::new(0., 0., 1200., 800.), |(_, free)| *free)
}

/// A place for controls under an area, above it, or inside at its foot when it fills the display.
/// It is wider than asked for by a margin on each side.
pub fn beside(area: &Rect, width: f32, height: f32) -> Rect {
    let free = free_space(Point::new(
        area.x + area.width / 2.,
        area.y + area.height / 2.,
    ));
    let x = area.x.clamp(free.x, (free.right() - width).max(free.x));
    let y = if area.bottom() + height <= free.bottom() {
        area.bottom()
    } else if area.y - height >= free.y {
        area.y - height
    } else {
        area.bottom().min(free.bottom()) - height - 4.
    };
    Rect::new(x - MARGIN, y, width + MARGIN * 2., height)
}

/// A place for a bar of buttons with a second row, and whether that row goes over the bar. The
/// frame has room for both and, on the far side of `area`, for their shadow.
pub fn bar_beside(area: &Rect, width: f32, roomy: bool) -> (Rect, bool) {
    let (first, second) = (bar_height(roomy), second_row(roomy));
    let free = free_space(Point::new(
        area.x + area.width / 2.,
        area.y + area.height / 2.,
    ));
    let x = area
        .x
        .clamp(free.x + 8., (free.right() - width - 8.).max(free.x + 8.));
    let bar = layout::bar(area, free.y, free.bottom() - layout::GAP, first, second);
    let height = layout::GAP + first + second + MARGIN;
    let y = row_top(&bar, second);
    let frame = Rect::new(x - MARGIN, y, width + MARGIN * 2., height);
    (frame, bar.second_above)
}

/// The same for a toolbar that was dragged with its corner to `at`, which is `width` wide in a window
/// with room for `widest`. Returns also how far from the left of the window it is.
pub fn bar_dragged(
    area: &Rect,
    at: Point,
    (width, widest): (f32, f32),
    roomy: bool,
) -> (Rect, f32, bool) {
    let (first, second) = (bar_height(roomy), second_row(roomy));
    let free = free_space(Point::new(at.x + width / 2., at.y + first / 2.));
    let (x, bar) = layout::dragged(at, (width, first), second, area, &free);
    let left = (x - MARGIN)
        .min(free.right() - 8. - widest - MARGIN)
        .max(free.x + 8. - MARGIN);
    let frame = Rect::new(
        left,
        row_top(&bar, second),
        widest + MARGIN * 2.,
        layout::GAP + first + second + MARGIN,
    );
    (frame, x - left, bar.second_above)
}

/// The upper edge of a window with a toolbar and room for its second row.
fn row_top(bar: &layout::Bar, second: f32) -> f32 {
    match bar.second_above {
        true => bar.y - second - MARGIN,
        false => bar.y - layout::GAP,
    }
}

/// A line around a part of the screen that lets the mouse through.
pub struct Border {
    color: Option<Hsla>,
}

pub fn border(area: Rect, cx: &mut App) -> anyhow::Result<WindowHandle<Border>> {
    let frame = Rect::new(
        area.x - BORDER,
        area.y - BORDER,
        area.width + BORDER * 2.,
        area.height + BORDER * 2.,
    );
    let window = floating(frame, false, cx, |_, cx| cx.new(|_| Border { color: None }))?;
    window.update(cx, |_, window, _| panel::set_click_through(window, true))??;
    Ok(window)
}

impl Border {
    pub fn set_color(&mut self, color: Hsla, cx: &mut Context<Self>) {
        self.color = Some(color);
        cx.notify();
    }
}

impl Render for Border {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // White between dark lines shows on every background.
        let line = self.color.unwrap_or(gpui::white());
        div()
            .size_full()
            .border_1()
            .border_color(rgba(0x00000066))
            .child(
                div()
                    .size_full()
                    .border_1()
                    .border_color(line)
                    .child(div().size_full().border_1().border_color(rgba(0x00000066))),
            )
    }
}

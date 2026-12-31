//! The frozen screen a capture is made from.

mod codes;
mod past;

use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, BorderStyle, Bounds, ClickEvent, Context, CursorStyle, Div, Entity,
    FocusHandle, Focusable, HitboxBehavior, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, Rgba, ScrollDelta,
    ScrollEvent, SharedString, Styled, Subscription, Task, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, canvas, div, fill, point, prelude::*, px, quad, rgba,
    size,
};
use snipeek_core::annotation::{Annotation, Handle};
use snipeek_core::color::{ColorFormat, Legibility, Rgb, contrast, legibility};
use snipeek_core::measure::{Gap, fit, gap};
use snipeek_core::ocr::{
    Place, TextLine, full_text, nearest, rects_between, sensitive_rects, text_between, within,
};
use snipeek_core::{Bitmap, Rect, layout};
use snipeek_platform::capture::DisplayShot;
use snipeek_platform::color::ToSrgb;
use snipeek_platform::translate::{Outcome, translate};
use snipeek_platform::windows::WindowInfo;
use snipeek_platform::{elements, input, ocr, panel, pasteboard};
use snipeek_store::Shot;

use crate::app::{self, Snipeek};
use crate::editor::{Editor, EditorHost};
use crate::lang::{is_chinese, tr};
use crate::motion::{self, Glide};
use crate::output::{self, Product};
use crate::scrub::Moment;
use crate::surface::{Surface, locate, place};
use crate::text_input::{TextEvent, TextInput};
use crate::theme::{self, RADIUS, Theme};
use crate::tool::Tool;
use crate::toolbar::{Stand, is_panel_above};
use crate::touch::{self, Canvas, Stroke};
use crate::ui::{self, IconButton, IconName, divider};
use crate::{float, long, loupe, notice, pin, recorder, toolbar};

use codes::Codes;
use past::Past;
pub use past::{edit, edit_on};

type At = snipeek_core::Point;

const SHADE: Rgba = Rgba {
    r: 0.,
    g: 0.,
    b: 0.,
    a: 0.42,
};
/// Behind a capture without a screen around it.
const NOTHING: Rgba = Rgba {
    r: 0.36,
    g: 0.36,
    b: 0.38,
    a: 1.,
};
/// How different two colors may be and still count as the same when looking for edges.
const TOLERANCE: u8 = 12;
/// The loupe shows this many pixels, each this many points wide.
const LOUPE: (i32, i32) = (19, 13);
const LOUPE_CELL: f32 = 8.;
/// The buttons after the tools and the dividers before and between them.
const ACTIONS: (usize, usize) = (6, 2);
const MENU: f32 = 220.;
/// How wide and how high the fields are in which a size is typed.
const SIZING: (f32, f32) = (252., 76.);
/// Widths by heights that are often asked for.
const RATIOS: [(f32, f32); 5] = [(1., 1.), (4., 3.), (3., 2.), (16., 9.), (9., 16.)];
/// The height of the size over a selection, with the gap between them.
const LABEL: f32 = 26.;
/// How thick the frame around a selection is, and how large its handles are.
const FRAME: (f32, f32) = (2., 10.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Capture,
    Text,
    Measure,
    LongCapture,
    Record,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Looking for what to capture.
    Picking,
    Drawing {
        from: At,
    },
    Selected,
}

enum Drag {
    Move {
        last: At,
    },
    /// The side stays as far from the mouse as it was when that took hold of it.
    Resize {
        handle: Handle,
        off: At,
        start: Rect,
    },
    Read,
}

/// What opens from a button of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    /// The rest of what can be done.
    More,
    /// What the QR codes in the selection say.
    Codes,
}

/// Where the toolbar goes, in points from the top left of the display.
#[derive(Clone, Copy)]
struct BarPlace {
    left: f32,
    y: f32,
    width: f32,
    second_above: bool,
}

/// The fields in which the size of the selection is typed.
struct Sizing {
    width: Entity<TextInput>,
    height: Entity<TextInput>,
    _typed: [Subscription; 2],
}

/// Something measured that stays on the screen.
enum Kept {
    Gap(Gap, At),
    Area(Rect),
}

/// The text of the whole display, read while the area is still being chosen.
enum Ahead {
    Reading,
    Ready(Vec<TextLine>),
}

/// The recognized text of the selection.
#[derive(Default)]
struct Reading {
    /// Tells the answers for this selection from those for earlier ones.
    round: u32,
    /// Whether it takes longer than reading alone does.
    slow: bool,
    /// Nothing while the text is still being read.
    lines: Option<Vec<TextLine>>,
    chosen: Option<(Place, Place)>,
    translation: Option<Result<String, String>>,
    translating: bool,
}

/// All positions are in pixels of `editor.base`, the picture of the whole display.
pub struct Overlay {
    mode: Mode,
    display_id: u32,
    /// Where the display is, in points from the top left of the main display.
    frame: Rect,
    /// Where the menu bar ends. A notch may hide what is over it.
    top: f32,
    windows: Vec<WindowInfo>,
    focus: FocusHandle,
    editor: Editor,
    surface: Surface,
    srgb: ToSrgb,
    phase: Phase,
    drag: Option<Drag>,
    mouse: At,
    /// Whether the mouse is on this display.
    hovered: bool,
    /// What could be captured under the mouse, the innermost first, and which of it is chosen.
    targets: Vec<Rect>,
    level: usize,
    by_element: bool,
    looking: bool,
    selection: Rect,
    /// The width by the height that the selection keeps to.
    ratio: Option<f32>,
    /// Whether the keyboard asks for equal sides at the moment.
    even: bool,
    sizing: Option<Sizing>,
    menu: Option<Menu>,
    /// Where the toolbar was dragged to, and where in it the mouse has hold of it.
    bar_at: Option<At>,
    bar_grab: Option<At>,
    codes: Codes,
    kept: Vec<Kept>,
    measured_from: Option<At>,
    first_color: Option<Rgb>,
    reading: Option<Reading>,
    ahead: Option<Ahead>,
    rounds: u32,
    on_backdrop: bool,
    /// Whether the overlay has made way for the windows of an input method.
    lowered: bool,
    past: Past,
    stroke: Stroke,
    /// What is lit on its way from one target to the next.
    glide: Glide,
    opened: Instant,
}

impl Focusable for Overlay {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorHost for Overlay {
    fn editor(&mut self) -> &mut Editor {
        &mut self.editor
    }

    fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn drag_bar(
        &mut self,
        at: Point<Pixels>,
        moment: Moment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = At::new(at.x.as_f32(), at.y.as_f32());
        let place = self.bar_place(touch::is_roomy(window));
        match moment {
            // Puts it back where it was.
            Moment::Down { clicks: 2 } => (self.bar_at, self.bar_grab) = (None, None),
            Moment::Down { .. } => {
                self.bar_grab = Some(At::new(at.x - place.left, at.y - place.y));
            }
            Moment::Move => {
                let Some(grab) = self.bar_grab else { return };
                self.bar_at = Some(At::new(at.x - grab.x, at.y - grab.y));
            }
            Moment::Up => {
                self.bar_grab = None;
                self.bar_at = self.bar_at.map(|_| At::new(place.left, place.y));
            }
        }
        cx.notify();
    }
}

/// Covers every display with its picture.
pub fn open(mode: Mode, shots: Vec<DisplayShot>, windows: Vec<WindowInfo>, cx: &mut App) {
    let mouse = panel::mouse().unwrap_or_default();
    let mut handles = Vec::new();
    for shot in shots {
        let (frame, windows) = (shot.frame, windows.clone());
        let has_mouse = frame.contains(mouse);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(frame.x), px(frame.y)),
                size(px(frame.width), px(frame.height)),
            ))),
            titlebar: None,
            focus: has_mouse,
            kind: WindowKind::PopUp,
            is_movable: false,
            window_background: WindowBackgroundAppearance::Opaque,
            inactive_frame_interval: None,
            ..Default::default()
        };
        let window = cx.open_window(options, |window, cx| {
            if let Err(error) = panel::make_overlay(window, frame) {
                eprintln!("the overlay does not cover the display: {error:#}");
            }
            touch::listen(window, cx);
            let overlay = cx.new(|cx| Overlay::new(mode, shot, windows, mouse, cx));
            window.focus(&overlay.focus_handle(cx), cx);
            overlay
        });
        match window {
            Ok(window) => handles.push(window),
            Err(error) => eprintln!("a display cannot be covered: {error:#}"),
        }
    }
    Snipeek::update(cx, |snipeek| snipeek.overlays = handles);
}

/// Chooses an area of a display, given in points from its top left.
pub fn select(display: u32, area: Rect, cx: &mut App) {
    for overlay in Snipeek::get(cx).overlays.clone() {
        let _ = overlay.update(cx, |overlay, window, cx| {
            if overlay.display_id == display {
                overlay.select_area(area, window, cx);
            }
        });
    }
}

pub fn close_all(cx: &mut App) {
    for window in Snipeek::update(cx, |snipeek| std::mem::take(&mut snipeek.overlays)) {
        let _ = window.update(cx, |overlay, window, cx| {
            overlay.editor.release(window, cx);
            overlay.surface.release(window, cx);
            overlay.past.release(window, cx);
            window.remove_window();
        });
    }
}

impl Overlay {
    fn new(
        mode: Mode,
        shot: DisplayShot,
        windows: Vec<WindowInfo>,
        mouse: At,
        cx: &mut Context<Self>,
    ) -> Self {
        let scale = shot.image.scale;
        let middle = At::new(
            shot.frame.x + shot.frame.width / 2.,
            shot.frame.y + shot.frame.height / 2.,
        );
        let mut overlay = Self {
            mode,
            display_id: shot.display_id,
            frame: shot.frame,
            top: (float::free_space(middle).y - shot.frame.y).max(0.),
            windows,
            focus: cx.focus_handle(),
            surface: Surface::new(&shot.image),
            srgb: ToSrgb::new(&shot.image),
            editor: Editor::new(shot.image, Vec::new(), &Snipeek::get(cx).settings),
            phase: Phase::Picking,
            drag: None,
            mouse: At::new(
                (mouse.x - shot.frame.x) * scale,
                (mouse.y - shot.frame.y) * scale,
            ),
            hovered: shot.frame.contains(mouse),
            targets: Vec::new(),
            level: 0,
            by_element: true,
            looking: false,
            selection: Rect::default(),
            ratio: None,
            even: false,
            sizing: None,
            menu: None,
            bar_at: None,
            bar_grab: None,
            codes: Codes::default(),
            kept: Vec::new(),
            measured_from: None,
            first_color: None,
            reading: None,
            ahead: None,
            rounds: 0,
            on_backdrop: false,
            lowered: false,
            past: Past::default(),
            stroke: Stroke::default(),
            glide: Glide::default(),
            opened: Instant::now(),
        };
        overlay.look_for_targets(cx);
        if matches!(mode, Mode::Capture | Mode::Text) {
            overlay.list_past(cx);
        }
        if mode == Mode::Text && overlay.hovered {
            overlay.read_ahead(cx);
        }
        overlay
    }

    fn scale(&self) -> f32 {
        self.editor.base.scale
    }

    /// How wide a pixel of the picture is, in points.
    fn zoom(&self) -> f32 {
        1. / self.scale()
    }

    fn whole(&self) -> Rect {
        Rect::new(
            0.,
            0.,
            self.editor.base.width as f32,
            self.editor.base.height as f32,
        )
    }

    pub fn has_selection(&self) -> bool {
        self.phase == Phase::Selected
    }

    pub fn is_measuring(&self) -> bool {
        self.mode == Mode::Measure && self.phase == Phase::Picking
    }

    /// Whether there is something measured to clear before leaving.
    fn has_measured(&self) -> bool {
        !self.kept.is_empty() || self.first_color.is_some()
    }

    fn at(&self, position: Point<Pixels>) -> At {
        locate(position, Point::default(), self.zoom())
    }

    /// A place of the picture on the desktop, in points.
    fn on_desktop(&self, at: At) -> At {
        At::new(
            self.frame.x + at.x * self.zoom(),
            self.frame.y + at.y * self.zoom(),
        )
    }

    fn window_under(&self, at: At) -> Option<&WindowInfo> {
        let at = self.on_desktop(at);
        // Above these come only the pointer and what the system draws over everything.
        self.windows
            .iter()
            .filter(|window| window.layer < 1000)
            .find(|window| {
                let covers_display = window.layer > 0
                    && window.frame.width >= self.frame.width
                    && window.frame.height >= self.frame.height;
                window.frame.contains(at) && !covers_display
            })
    }

    fn in_picture(&self, frame: &Rect) -> Rect {
        frame
            .translate(-self.frame.x, -self.frame.y)
            .scale(self.scale())
            .intersect(&self.whole())
    }

    /// Finds the window under the mouse at once and the elements in it a moment later.
    fn look_for_targets(&mut self, cx: &mut Context<Self>) {
        let at = self.mouse;
        let window = self
            .window_under(at)
            .map(|window| (window.pid, window.frame));
        let kept_level = self.level;
        let mut targets: Vec<Rect> = window
            .iter()
            .map(|(_, frame)| self.in_picture(frame))
            .collect();
        targets.push(self.whole());
        targets.dedup();
        let stale = self
            .targets
            .get(self.level)
            .is_none_or(|rect| !rect.contains(at));
        if !self.by_element || self.targets.last() != targets.last() || stale {
            self.targets = targets.clone();
            self.level = 0;
        }
        let Some((pid, _)) = window.filter(|_| self.by_element && !self.looking) else {
            return;
        };
        self.looking = true;
        let place = self.on_desktop(at);
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { elements::at(pid, place) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.looking = false;
                if this.phase != Phase::Picking {
                    return;
                }
                if this.mouse != at {
                    // The mouse has moved on while the app was answering.
                    this.look_for_targets(cx);
                    return;
                }
                let mut inner: Vec<Rect> = found
                    .iter()
                    .map(|frame| this.in_picture(frame))
                    .filter(|rect| rect.width >= 8. && rect.height >= 8.)
                    .collect();
                inner.extend(targets);
                inner.dedup();
                if inner != this.targets {
                    this.level = if this.targets.len() == inner.len() {
                        kept_level
                    } else {
                        0
                    };
                    this.targets = inner;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn target(&self) -> Option<Rect> {
        self.targets
            .get(self.level.min(self.targets.len().saturating_sub(1)))
            .copied()
    }

    fn select(&mut self, selection: Rect, window: &mut Window, cx: &mut Context<Self>) {
        let corner = |x: f32, y: f32| At::new(x.round(), y.round());
        let (from, to) = (
            corner(selection.x, selection.y),
            corner(selection.right(), selection.bottom()),
        );
        self.selection = Rect::from_corners(from, to).intersect(&self.whole());
        self.phase = Phase::Selected;
        self.bar_at = None;
        self.make_roomy(self.stroke.is_down(), window);
        cx.notify();
        match self.mode {
            Mode::Text => self.read(cx),
            Mode::LongCapture => self.start_long_capture(window, cx),
            Mode::Record => self.start_recording(window, cx),
            Mode::Capture | Mode::Measure => {}
        }
    }

    /// Makes the controls large enough for a finger, if that is wanted and there is room.
    fn make_roomy(&self, wanted: bool, window: &Window) {
        let widest = bar_width(true).max(toolbar::looks_width(true));
        touch::set_roomy(wanted && widest + 16. <= self.frame.width, window);
    }

    /// Chooses an area given in points from the top left of the display.
    pub fn select_area(&mut self, area: Rect, window: &mut Window, cx: &mut Context<Self>) {
        self.select(area.scale(self.scale()), window, cx);
    }

    /// What is drawn from a point to the mouse.
    fn drawn(&self, from: At) -> Rect {
        let ratio = self.ratio.or(self.even.then_some(1.));
        match ratio {
            None => Rect::from_corners(from, self.mouse),
            Some(ratio) => Handle::BottomRight.resize_in_ratio(
                &Rect::new(from.x, from.y, 0., 0.),
                self.mouse,
                ratio,
                &self.whole(),
            ),
        }
    }

    /// Gives the selection another size, in pixels, from its corner on or as near to it as the
    /// display allows. With a fixed ratio one side is enough.
    fn set_size(&mut self, width: f32, height: f32) {
        let (whole, area) = (self.whole(), self.selection);
        let (mut width, mut height) = (width.max(1.), height.max(1.));
        let over = (width / whole.width).max(height / whole.height).max(1.);
        if self.ratio.is_some() {
            (width, height) = (width / over, height / over);
        }
        let width = width.round().clamp(1., whole.width);
        let height = height.round().clamp(1., whole.height);
        let x = area.x.min(whole.width - width);
        let y = area.y.min(whole.height - height);
        self.selection = Rect::new(x, y, width, height);
    }

    /// Holds the selection to a width by a height, or lets go of that.
    fn set_ratio(&mut self, ratio: Option<f32>, cx: &mut Context<Self>) {
        self.ratio = ratio;
        if let Some(ratio) = ratio {
            // About as large as before.
            let Rect { width, height, .. } = self.selection;
            let height = (width * height / ratio).sqrt();
            self.set_size(height * ratio, height);
            self.show_size(None, cx);
        }
        cx.notify();
    }

    /// The pixels of the picture that a typed 1 stands for.
    fn unit(&self, cx: &App) -> f32 {
        match Snipeek::get(cx).settings.pixels {
            true => 1.,
            false => self.scale(),
        }
    }

    fn open_sizing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.close_panels(cx);
        self.menu = None;
        let mut field =
            |is_width: bool| {
                let input = cx.new(|cx| TextInput::new("", cx));
                let typed =
                    cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                        match event {
                            TextEvent::Changed => {
                                let typed = input.read(cx).text().trim().parse::<f32>();
                                if let Some(value) = typed.ok().filter(|value| *value >= 1.) {
                                    this.type_size(is_width, value * this.unit(cx), cx);
                                }
                            }
                            TextEvent::Submitted | TextEvent::Cancelled => {
                                this.close_sizing(window, cx)
                            }
                        }
                    });
                (input, typed)
            };
        let ((width, first), (height, second)) = (field(true), field(false));
        self.sizing = Some(Sizing {
            width,
            height,
            _typed: [first, second],
        });
        self.show_size(None, cx);
        self.type_into_size(true, window, cx);
        cx.notify();
    }

    fn type_into_size(&self, is_width: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sizing) = &self.sizing {
            let input = if is_width {
                &sizing.width
            } else {
                &sizing.height
            };
            input.update(cx, |input, cx| input.select_all(cx));
            window.focus(&input.focus_handle(cx), cx);
        }
    }

    fn type_size(&mut self, is_width: bool, length: f32, cx: &mut Context<Self>) {
        let Rect { width, height, .. } = self.selection;
        let (width, height) = match (is_width, self.ratio) {
            (true, Some(ratio)) => (length, length / ratio),
            (false, Some(ratio)) => (length * ratio, length),
            (true, None) => (length, height),
            (false, None) => (width, length),
        };
        self.set_size(width, height);
        self.show_size(Some(is_width), cx);
        cx.notify();
    }

    /// Writes the size into its fields, except the one that is being typed in.
    fn show_size(&self, typing: Option<bool>, cx: &mut Context<Self>) {
        let Some(sizing) = &self.sizing else { return };
        let unit = self.unit(cx);
        let Rect { width, height, .. } = self.selection;
        if typing != Some(true) {
            let text = short(width / unit);
            sizing.width.update(cx, |input, cx| input.show(text, cx));
        }
        if typing != Some(false) {
            let text = short(height / unit);
            sizing.height.update(cx, |input, cx| input.show(text, cx));
        }
    }

    fn close_sizing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sizing.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.at(event.position);
        self.mouse = at;
        if self.editor.is_picking_color() {
            let keys = event.modifiers;
            self.editor.mouse_down(at, 1, keys, self.zoom(), window, cx);
            return;
        }
        self.close_sizing(window, cx);
        // A click beside the menu only closes it.
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.phase == Phase::Picking {
            if self.mode == Mode::Measure {
                self.measured_from = Some(at);
            } else {
                self.phase = Phase::Drawing { from: at };
            }
            cx.notify();
            return;
        }
        if let Some(reading) = &mut self.reading {
            let start = reading.lines.as_ref().and_then(|lines| nearest(lines, at));
            reading.chosen = start.map(|place| (place, place));
            self.drag = Some(Drag::Read);
            cx.notify();
            return;
        }
        self.editor.by_finger = self.stroke.is_down();
        // A finger covers more, but the middle of a small selection still has to move it.
        let shortest = self.selection.width.min(self.selection.height);
        let reach = match self.stroke.is_down() {
            true => (22. * self.scale()).min((shortest / 3.).max(8. * self.scale())),
            false => 7. * self.scale(),
        };
        let handle = Handle::CORNERS_AND_SIDES
            .into_iter()
            .map(|handle| (handle, handle.position(&self.selection)))
            .filter(|(_, place)| place.distance(at) <= reach)
            .min_by(|(_, a), (_, b)| a.distance(at).total_cmp(&b.distance(at)));
        if let Some((handle, place)) = handle.filter(|_| !self.editor.is_typing()) {
            let off = At::new(place.x - at.x, place.y - at.y);
            let start = self.selection;
            self.drag = Some(Drag::Resize { handle, off, start });
            return;
        }
        let inside = self.selection.contains(at);
        let (zoom, keys) = (self.zoom(), event.modifiers);
        self.editor.area = self.selection;
        if (inside || self.editor.is_typing())
            && self
                .editor
                .mouse_down(at, event.click_count, keys, zoom, window, cx)
        {
            return;
        }
        if inside && event.click_count == 2 {
            self.copy(window, cx);
        } else if inside {
            self.drag = Some(Drag::Move { last: at });
        } else if self.editor.document.items().is_empty() {
            self.phase = Phase::Drawing { from: at };
            cx.notify();
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.at(event.position);
        self.even = event.modifiers.shift;
        if at == self.mouse && self.hovered {
            return;
        }
        self.mouse = at;
        if !self.hovered {
            self.hovered = true;
            // The keys go where the mouse is.
            let _ = panel::make_key(window);
            app::others_lost_mouse(self.display_id, cx);
        }
        let whole = self.whole();
        match &mut self.drag {
            Some(Drag::Move { last }) => {
                let (dx, dy) = ((at.x - last.x).round(), (at.y - last.y).round());
                *last = At::new(last.x + dx, last.y + dy);
                let area = self.selection;
                self.selection.x = (area.x + dx).clamp(0., whole.width - area.width);
                self.selection.y = (area.y + dy).clamp(0., whole.height - area.height);
            }
            Some(Drag::Resize { handle, off, start }) => {
                let to = At::new(
                    (at.x + off.x).round().clamp(0., whole.width),
                    (at.y + off.y).round().clamp(0., whole.height),
                );
                let own = start.width / start.height;
                let resized = match self.ratio.or(self.even.then_some(own)) {
                    Some(ratio) => rounded(&handle.resize_in_ratio(start, to, ratio, &whole)),
                    None => handle.resize(start, to),
                };
                if resized.width >= 1. && resized.height >= 1. {
                    self.selection = resized;
                }
            }
            Some(Drag::Read) => {
                if let Some(reading) = &mut self.reading
                    && let (Some(lines), Some((from, _))) = (&reading.lines, reading.chosen)
                    && let Some(to) = nearest(lines, at)
                {
                    reading.chosen = Some((from, to));
                }
            }
            None if self.phase == Phase::Selected => {
                self.editor.mouse_move(at, event.modifiers, cx);
            }
            None if self.phase == Phase::Picking && self.mode != Mode::Measure => {
                self.look_for_targets(cx);
            }
            None => {}
        }
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.at(event.position);
        self.mouse = at;
        self.drag = None;
        self.editor.mouse_up(cx);
        cx.notify();
        if let Some(from) = self.measured_from.take() {
            let area = Rect::from_corners(from, at);
            if area.width.max(area.height) > 4. * self.scale() {
                self.kept.push(Kept::Area(area));
            } else if let Some(found) = self.gap_at(at) {
                self.kept.push(Kept::Gap(found, at));
            }
            cx.notify();
        }
        if let Phase::Drawing { from } = self.phase {
            let drawn = self.drawn(from);
            let is_click = drawn.width.max(drawn.height) < 4. * self.scale();
            if is_click && self.past.is_shown() {
                // Which windows there were is not known, so the selection stays.
                self.phase = Phase::Selected;
            } else if is_click {
                // A click takes what is under the mouse.
                self.look_for_targets(cx);
                let target = self.target().unwrap_or(self.whole());
                self.select(target, window, cx);
            } else {
                self.select(drawn, window, cx);
            }
        }
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let up = match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => pixels.y.as_f32() / 12.,
        };
        if self.phase == Phase::Selected && self.reading.is_none() && up.abs() > 0.5 {
            self.editor.resize(up > 0., cx);
        }
        if self.phase != Phase::Picking || self.targets.is_empty() {
            return;
        }
        if up > 0.5 {
            self.level = (self.level + 1).min(self.targets.len() - 1);
        } else if up < -0.5 {
            self.level = self.level.saturating_sub(1);
        }
        cx.notify();
    }

    /// Goes back a step, or leaves when there is none.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_typing() {
            self.editor.finish_typing(window, cx);
            window.focus(&self.focus, cx);
        } else if self.reading.is_some() && self.mode != Mode::Text {
            self.reading = None;
        } else if self.past.is_shown() {
            self.end_past(window, cx);
        } else if self.phase == Phase::Selected && self.mode == Mode::Capture {
            self.editor.release(window, cx);
            let base = self.editor.base.clone();
            self.editor = Editor::new(base, Vec::new(), &Snipeek::get(cx).settings);
            (self.menu, self.sizing) = (None, None);
            self.phase = Phase::Picking;
            self.look_for_targets(cx);
        } else if self.has_measured() {
            self.kept.clear();
            self.first_color = None;
        } else {
            leave(cx);
            return;
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // What is typed into a field belongs to that.
        if self.editor.is_typing() || !self.focus.is_focused(window) {
            return;
        }
        cx.stop_propagation();
        let key = &event.keystroke;
        let (name, keys) = (key.key.as_str(), key.modifiers);
        if self.phase == Phase::Selected {
            if name == "escape" && self.menu.take().is_some() {
                cx.notify();
                return;
            }
            if self.reading.is_none() && self.editor.key_down(key, window, cx) {
                self.menu = None;
                return;
            }
            match name {
                "," => self.go_through_past(true, window, cx),
                "." => self.go_through_past(false, window, cx),
                "tab" if self.reading.is_none() => self.open_sizing(window, cx),
                "s" if keys.platform && keys.shift => self.save_as(window, cx),
                "escape" if self.reading.is_some() => self.back(window, cx),
                "escape" => leave(cx),
                "enter" => self.copy(window, cx),
                "c" if keys.platform => self.copy(window, cx),
                "s" if keys.platform => self.save(window, cx),
                "p" if keys.platform => self.pin(window, cx),
                "a" if keys.platform => {
                    if let Some(reading) = &mut self.reading {
                        reading.chosen = everything(reading);
                    }
                }
                "f" if !keys.platform => self.fit(cx),
                "d" if !keys.platform => self.on_backdrop = !self.on_backdrop,
                "left" | "right" | "up" | "down" => self.nudge(name, keys.platform, keys.shift),
                _ => {}
            }
            cx.notify();
            return;
        }
        match name {
            "escape" => self.back(window, cx),
            "c" => self.copy_color(cx),
            "x" if self.mode == Mode::Measure => {
                self.first_color = match self.first_color {
                    Some(_) => None,
                    None => self.color_at(self.mouse),
                };
            }
            "f" => {
                Snipeek::update_settings(cx, |settings| {
                    settings.color_format = settings.color_format.next()
                });
            }
            "tab" => {
                self.by_element = !self.by_element;
                self.targets.clear();
                self.look_for_targets(cx);
            }
            "enter" => {
                let target = self.target().unwrap_or(self.whole());
                if self.mode != Mode::Measure {
                    self.select(target, window, cx);
                }
            }
            "left" | "right" | "up" | "down" => {
                let step = if keys.shift { 10. } else { 1. };
                let (dx, dy) = direction(name);
                let to = At::new(self.mouse.x + dx * step, self.mouse.y + dy * step);
                input::move_mouse(self.on_desktop(to));
            }
            "," => self.go_through_past(true, window, cx),
            "." => self.go_through_past(false, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Moves the selection by a pixel, or with a modifier moves one of its sides.
    fn nudge(&mut self, name: &str, grow: bool, shrink: bool) {
        let ((dx, dy), whole, area) = (direction(name), self.whole(), self.selection);
        let (mut left, mut top, mut right, mut bottom) =
            (area.x, area.y, area.right(), area.bottom());
        if grow || shrink {
            // Growing moves the side the arrow points to, shrinking the opposite one.
            let first = (dx + dy < 0.) == grow;
            match (dx != 0., first) {
                (true, true) => left += dx,
                (true, false) => right += dx,
                (false, true) => top += dy,
                (false, false) => bottom += dy,
            }
        } else {
            (left, right, top, bottom) = (left + dx, right + dx, top + dy, bottom + dy);
        }
        let moved = Rect::new(left, top, right - left, bottom - top);
        if let Some(ratio) = self.ratio.filter(|_| grow || shrink) {
            let width = match dx != 0. {
                true => moved.width,
                false => moved.height * ratio,
            };
            self.set_size(width, width / ratio);
            return;
        }
        let inside = left >= 0. && top >= 0. && right <= whole.width && bottom <= whole.height;
        if inside && moved.width >= 1. && moved.height >= 1. {
            self.selection = moved;
        }
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        if let Some(fitted) = fit(&self.editor.base, self.selection, TOLERANCE) {
            self.selection = fitted;
            self.ratio = None;
            cx.notify();
        }
    }

    fn gap_at(&self, at: At) -> Option<Gap> {
        (at.x >= 0. && at.y >= 0.)
            .then(|| gap(&self.editor.base, at.x as u32, at.y as u32, TOLERANCE))?
    }

    fn color_at(&self, at: At) -> Option<Rgb> {
        let inside = at.x >= 0. && at.y >= 0.;
        let pixel = inside.then(|| self.editor.base.pixel(at.x as u32, at.y as u32))??;
        Some(self.srgb.convert(pixel))
    }

    fn copy_color(&mut self, cx: &mut Context<Self>) {
        let Some(color) = self.color_at(self.mouse) else {
            return;
        };
        let text = Snipeek::get(cx).settings.color_format.write(color);
        leave(cx);
        match pasteboard::copy_text(&text) {
            Ok(()) => notice::show(tr(format!("已复制 {text}"), format!("Copied {text}")), cx),
            Err(error) => output::failed(tr("未能复制颜色", "Couldn’t copy the color"), &error, cx),
        }
    }

    fn product(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Product> {
        self.editor.finish_typing(window, cx);
        let marks = self.editor.document.items();
        let mut product = Product::cut(&self.editor.base, self.selection, marks).ok()?;
        let middle = At::new(
            self.selection.x + self.selection.width / 2.,
            self.selection.y + self.selection.height / 2.,
        );
        if !self.tell_past(&mut product)
            && let Some(window) = self.window_under(middle)
        {
            (product.app, product.title) = (window.app.clone(), window.title.clone());
        }
        product.on_backdrop = self.on_backdrop;
        Some(product)
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(reading) = &self.reading {
            let Some(lines) = &reading.lines else { return };
            let text = match reading.chosen {
                Some((from, to)) if from != to => text_between(lines, from, to),
                _ => full_text(lines),
            };
            leave(cx);
            copy_text(&text, cx);
            self.end_history(cx);
            return;
        }
        if let Some(product) = self.product(window, cx) {
            leave(cx);
            output::copy(product, cx);
            self.end_history(cx);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(product) = self.product(window, cx) {
            leave(cx);
            output::save(product, cx);
        }
    }

    /// Asks for the name and the place of the file.
    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(product) = self.product(window, cx) {
            leave(cx);
            cx.defer(move |cx| output::save_as(product, cx));
        }
    }

    /// Captures the same area anew after a while, as for what only shows under the mouse.
    fn retake(&mut self, cx: &mut Context<Self>) {
        let (display, area) = (self.display_id, self.area());
        leave(cx);
        cx.defer(move |cx| app::capture_later(Some((display, area)), cx));
    }

    /// Pins the selection where it is on the screen.
    pub fn pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::Selected {
            let Some(target) = self.target() else { return };
            self.selection = target;
        }
        let Some(product) = self.product(window, cx) else {
            return;
        };
        let at = self.on_desktop(At::new(self.selection.x, self.selection.y));
        leave(cx);
        pin::open_at(product.image.clone(), product.marks.clone(), at, cx);
        output::keep(product, cx);
        self.end_history(cx);
    }

    /// The selection in points from the top left of its display.
    fn area(&self) -> Rect {
        self.selection.scale(self.zoom())
    }

    fn start_long_capture(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (display, area, frame) = (self.display_id, self.area(), self.frame);
        leave(cx);
        cx.defer(move |cx| long::start(display, area, frame, cx));
    }

    fn start_recording(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (display, area, frame) = (self.display_id, self.area(), self.frame);
        leave(cx);
        cx.defer(move |cx| recorder::prepare(display, area, frame, cx));
    }

    /// Reads the whole display, which takes a second and is mostly done when an area is chosen.
    fn read_ahead(&mut self, cx: &mut Context<Self>) {
        self.ahead = Some(Ahead::Reading);
        let image = self.editor.base.clone();
        cx.spawn(async move |this, cx| {
            let lines = cx
                .background_spawn(async move { ocr::recognize(&image) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.ahead.is_none() {
                    return;
                }
                match lines {
                    Ok(lines) => this.ahead = Some(Ahead::Ready(lines)),
                    Err(error) => {
                        eprintln!("the display cannot be read: {error:#}");
                        this.ahead = None;
                    }
                }
                if this.reading.as_ref().is_some_and(|it| it.lines.is_none()) {
                    this.read(cx);
                }
            });
        })
        .detach();
    }

    /// Reads the text of the selection.
    fn read(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.rounds += 1;
        let round = self.rounds;
        let mut reading = Reading {
            round,
            ..Reading::default()
        };
        if let Some(Ahead::Ready(lines)) = &self.ahead {
            reading.lines = Some(within(lines, &self.selection));
            self.reading = Some(reading);
            return;
        }
        self.reading = Some(reading);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(reading) = &mut this.reading
                    && reading.round == round
                {
                    reading.slow = true;
                    cx.notify();
                }
            });
        })
        .detach();
        // A small area is read sooner than the rest of the display, a large one is not.
        let share = self.selection.width * self.selection.height
            / (self.whole().width * self.whole().height);
        if self.ahead.is_some() && share > 0.25 {
            return;
        }
        let Ok(image) = self.editor.base.crop(self.selection) else {
            return;
        };
        let origin = self.selection;
        cx.spawn(async move |this, cx| {
            let lines = cx
                .background_spawn(async move { ocr::recognize(&image) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(reading) = &mut this.reading else {
                    return;
                };
                if reading.round != round || reading.lines.is_some() {
                    return;
                }
                let mut lines = lines.unwrap_or_else(|error| {
                    eprintln!("the text cannot be read: {error:#}");
                    Vec::new()
                });
                for line in &mut lines {
                    line.rect = line.rect.translate(origin.x, origin.y);
                    for unit in &mut line.units {
                        unit.rect = unit.rect.translate(origin.x, origin.y);
                    }
                }
                reading.lines = Some(lines);
                cx.notify();
            });
        })
        .detach();
    }

    fn translate(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        let Some(lines) = &reading.lines else { return };
        let text = match reading.chosen {
            Some((from, to)) if from != to => text_between(lines, from, to),
            _ => full_text(lines),
        };
        if text.is_empty() || reading.translating {
            return;
        }
        reading.translating = true;
        let target = if is_chinese() { "zh-Hans" } else { "en" };
        cx.spawn(async move |this, cx| {
            let outcome = translate(&text, target).await;
            let _ = this.update(cx, |this, cx| {
                let Some(reading) = &mut this.reading else { return };
                reading.translating = false;
                reading.translation = Some(match outcome {
                    Outcome::Translated(text) => Ok(text),
                    Outcome::NotInstalled(_) => Err(tr(
                        "暂无法翻译，需先在「系统设置 > 通用 > 语言与地区 > 翻译语言」中下载该语言。",
                        "Download this language first in System Settings > General > Language & Region > Translation Languages.",
                    )
                    .into()),
                    Outcome::NotSupported(_) => {
                        Err(tr("暂不支持翻译该语言", "This language isn’t supported yet").into())
                    }
                    Outcome::Failed(reason) => {
                        eprintln!("the translation failed: {reason}");
                        Err(tr("翻译失败，请稍后再试", "Couldn’t translate. Try again.").into())
                    }
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Puts a mosaic over phone numbers, keys and the like.
    fn hide_private_parts(&mut self, cx: &mut Context<Self>) {
        let Some(lines) = self
            .reading
            .as_ref()
            .and_then(|reading| reading.lines.as_ref())
        else {
            return;
        };
        let scale = self.scale();
        let rects = sensitive_rects(lines);
        if rects.is_empty() {
            notice::show(tr("没有找到隐私信息", "Nothing private found"), cx);
            return;
        }
        self.reading = None;
        self.mode = Mode::Capture;
        for rect in rects {
            let pad = 2. * scale;
            let rect = Rect::new(
                rect.x - pad,
                rect.y - pad,
                rect.width + pad * 2.,
                rect.height + pad * 2.,
            );
            let style = snipeek_core::annotation::Style::default();
            let shape = snipeek_core::annotation::Shape::Mosaic {
                rect,
                block: 10. * scale,
            };
            self.editor.document.add(shape, style);
        }
        cx.notify();
    }

    fn size_label(&self, area: &Rect, cx: &App) -> String {
        size_label(area.width, area.height, self.scale(), cx)
    }

    fn loupe(&self, cx: &App) -> Div {
        let theme = Theme::get(cx);
        let (width, height) = (LOUPE.0 as f32 * LOUPE_CELL, LOUPE.1 as f32 * LOUPE_CELL);
        let cells = loupe::cells(&self.editor.base, self.mouse, LOUPE, LOUPE_CELL);
        let color = self.color_at(self.mouse).unwrap_or_default();
        let value = Snipeek::get(cx).settings.color_format.write(color);
        let (left, top) = (self.mouse.x * self.zoom(), self.mouse.y * self.zoom());
        let area = match self.phase {
            Phase::Drawing { from } => Some(self.drawn(from)),
            _ => self.target().filter(|_| self.mode != Mode::Measure),
        };
        let position = format!("{}, {}", (left).round(), (top).round());
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .justify_between()
                .child(div().text_color(theme.muted).child(label))
                .child(value)
        };
        let against = self
            .first_color
            .map(|first| (first, contrast(first, color)));
        // Keys are of no use to a finger.
        let hints: &[&str] = match self.mode {
            _ if self.stroke.is_down() => &[],
            Mode::Measure => &[
                tr("C 复制颜色 · X 比较颜色", "C copy · X compare"),
                match self.has_measured() {
                    true => tr("Esc 清除", "Esc clear"),
                    false => tr("Esc 退出", "Esc exit"),
                },
            ],
            _ if self.has_past() => &[
                tr("C 复制颜色 · F 换格式", "C copy · F format"),
                tr("按「,」查看历史截图", "Press , for history"),
            ],
            _ => &[tr("C 复制颜色 · F 换格式", "C copy · F format")],
        };
        let lines = 3. + f32::from(against.is_some()) + hints.len() as f32;
        let (panel_width, panel_height) = (width + 2., height + lines * 17. + 16.);
        // Beside the mouse, on whichever side there is room, or over the finger that hides it.
        let away = if self.stroke.is_down() { 56. } else { 20. };
        let (left, top) = if self.stroke.is_down() && top - away - panel_height >= self.top {
            let left = left - panel_width / 2.;
            let last = self.frame.width - panel_width - 8.;
            (left.clamp(8., last), top - away - panel_height)
        } else {
            let left = if left + away + panel_width > self.frame.width {
                left - away - panel_width
            } else {
                left + away
            };
            let top = if top + away + panel_height > self.frame.height {
                top - away - panel_height
            } else {
                top + away
            };
            (left, top.max(self.top))
        };
        ui::panel(cx)
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(panel_width))
            .overflow_hidden()
            .text_size(px(11.))
            .child(cells.w(px(width)).h(px(height)))
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.line)
                    .px(px(8.))
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(row(tr("位置", "Position"), position))
                    .when_some(area, |rows, area| {
                        rows.child(row(tr("大小", "Size"), self.size_label(&area, cx)))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded(px(2.))
                                    .border_1()
                                    .border_color(theme.line)
                                    .bg(toolbar::rgb_of([color[0], color[1], color[2], 255])),
                            )
                            .child(value),
                    )
                    .when_some(against, |rows, (_, ratio)| {
                        rows.child(row(tr("对比度", "Contrast"), contrast_label(ratio)))
                    })
                    .children(
                        hints
                            .iter()
                            .map(|hint| div().text_color(theme.faint).child(*hint)),
                    ),
            )
    }

    /// The toolbar, its second row and the panel that is open, each on its place.
    fn bars(&self, roomy: bool, cx: &mut Context<Self>) -> [Option<Div>; 3] {
        let host = cx.entity();
        let button = |id: &'static str, icon, hint: &'static str, keys: &'static str| {
            IconButton::new(id, icon, hint).keys(keys)
        };
        let bar = if let Some(reading) = &self.reading {
            let empty = reading.lines.as_ref().is_some_and(Vec::is_empty);
            let label = match &reading.lines {
                None if reading.slow => tr(
                    "正在准备，首次识别约需15秒",
                    "Getting ready, about 15 seconds the first time",
                )
                .to_owned(),
                None => tr("正在识别文字", "Reading text").to_owned(),
                Some(_) if empty => tr("没有找到文字", "No text found").to_owned(),
                Some(lines) => {
                    let count = full_text(lines)
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .count();
                    tr(format!("共{count}个字"), format!("{count} characters"))
                }
            };
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(toolbar::grip(&host, cx))
                .child(
                    div()
                        .pl(px(4.))
                        .pr(px(8.))
                        .text_color(Theme::get(cx).muted)
                        .child(label),
                )
                .child(divider(cx))
                .child(
                    button(
                        "translate",
                        IconName::Languages,
                        tr("翻译", "Translate"),
                        "",
                    )
                    .disabled(empty || reading.lines.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.translate(cx))),
                )
                .child(
                    button(
                        "hide",
                        IconName::EyeOff,
                        tr("给隐私信息打码", "Hide private info"),
                        "",
                    )
                    .disabled(empty || reading.lines.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.hide_private_parts(cx))),
                )
                .child(
                    button("close", IconName::X, tr("关闭", "Close"), "Esc")
                        .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                )
                .child(self.copy_button(empty || reading.lines.is_none(), roomy, cx))
        } else {
            let open = |menu: Menu| {
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.close_sizing(window, cx);
                    this.editor.close_panels(cx);
                    this.menu = (this.menu != Some(menu)).then_some(menu);
                    cx.notify();
                })
            };
            let code_hint = match self.codes.found.is_empty() {
                true => tr("没有找到二维码", "No QR code found"),
                false => tr("识别二维码", "Read QR code"),
            };
            toolbar::tools(&self.editor, &host, cx)
                .child(divider(cx))
                .child(
                    button(
                        "read",
                        IconName::ScanText,
                        tr("识别文字", "Recognize text"),
                        "",
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
                )
                .child(
                    button("codes", IconName::QrCode, code_hint, "")
                        .disabled(self.codes.found.is_empty())
                        .chosen(self.menu == Some(Menu::Codes))
                        .on_click(open(Menu::Codes)),
                )
                .child(
                    button("more", IconName::Ellipsis, tr("更多", "More"), "")
                        .chosen(self.menu == Some(Menu::More))
                        .on_click(open(Menu::More)),
                )
                .child(divider(cx))
                .child(
                    button("close", IconName::X, tr("关闭", "Close"), "Esc")
                        .on_click(cx.listener(|_, _, _, cx| leave(cx))),
                )
                .child(
                    button("pin", IconName::Pin, tr("贴图", "Pin"), "⌘P")
                        .on_click(cx.listener(|this, _, window, cx| this.pin(window, cx))),
                )
                .child(
                    button("save", IconName::Download, tr("保存", "Save"), "⌘S")
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                )
                .child(self.copy_button(false, roomy, cx))
        };
        let place = self.bar_place(roomy);
        let panel = match self.menu {
            Some(Menu::More) => Some(self.menu_height(roomy)),
            Some(Menu::Codes) => Some(self.codes_height(roomy)),
            None => toolbar::panel_height(&self.editor, roomy, cx),
        };
        let mut stand = Stand {
            left: place.left,
            top: place.y,
            width: place.width,
            room: (self.frame.width, self.frame.height),
            second_above: place.second_above,
            panel_above: false,
        };
        let free = (self.top, self.frame.height);
        stand.panel_above = panel
            .is_some_and(|height| is_panel_above(place.y, height, free, place.second_above, roomy));
        let bar = ui::panel(cx).p(px(3.)).child(bar);
        if self.reading.is_some() {
            // How wide it is depends on what was read.
            let bar = bar.absolute().top(px(place.y));
            let bar = match self.bar_at {
                Some(_) => bar.left(px(place.left)),
                None => bar.right(px(self.frame.width - place.left - place.width)),
            };
            return [Some(bar), None, None];
        }
        let bar = stand.bar(bar);
        let (looks, panel) = toolbar::around(&self.editor, &host, &stand, roomy, cx);
        let menu = self.menu.map(|menu| {
            let (index, width) = match menu {
                Menu::Codes => (1, Self::CODES_WIDTH),
                Menu::More => (2, MENU),
            };
            let index = toolbar::BUTTONS.0 + index;
            let middle = stand.left + toolbar::middle_of(index, toolbar::BUTTONS.1 + 1, roomy);
            let place = stand.panel(middle, width, looks.is_some(), roomy);
            match menu {
                Menu::Codes => place.child(self.codes_panel(roomy, cx)),
                Menu::More => place.child(self.menu(cx)),
            }
        });
        [Some(bar), looks, menu.or(panel)]
    }

    /// What most captures are for, so it stands out from the rest.
    fn copy_button(&self, disabled: bool, roomy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        ui::text_button("copy", tr("复制", "Copy"), ui::Weight::Strong, cx)
            .w(px(copy_width(roomy)))
            .px_0()
            .ml(px(2.))
            .when(disabled, |button| button.opacity(0.4))
            .when(!disabled, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.copy(window, cx)))
            })
            .tooltip(|_, cx| ui::hint_view(tr("复制", "Copy").into(), "⏎".into(), cx))
    }

    fn menu_height(&self, roomy: bool) -> f32 {
        ui::menu_row_height(roomy) * 6. + 9. + 8. + 2.
    }

    /// What is asked for less often than what has a button.
    fn menu(&self, cx: &mut Context<Self>) -> Div {
        type Act = fn(&mut Overlay, &mut Window, &mut Context<Overlay>);
        let row = |id, picture, label: SharedString, keys, chosen, act: Act| {
            let done = cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.menu = None;
                act(this, window, cx);
                cx.notify();
            });
            ui::menu_row(id, picture, label, keys, chosen, cx).on_click(done)
        };
        let fit = row(
            "fit",
            IconName::Shrink,
            tr("贴合内容", "Fit to content").into(),
            "F",
            false,
            |this, _, cx| this.fit(cx),
        );
        let backdrop = row(
            "backdrop",
            IconName::Image,
            tr("添加背景", "Add background").into(),
            "D",
            self.on_backdrop,
            |this, _, _| this.on_backdrop = !this.on_backdrop,
        );
        let long = row(
            "long",
            IconName::GalleryVertical,
            tr("长截图", "Long capture").into(),
            "",
            false,
            |this, window, cx| this.start_long_capture(window, cx),
        );
        let record = row(
            "record",
            IconName::Video,
            tr("录屏", "Record").into(),
            "",
            false,
            |this, window, cx| this.start_recording(window, cx),
        );
        let delay = Snipeek::get(cx).settings.delay;
        let retake = row(
            "retake",
            IconName::Timer,
            tr(
                format!("{delay}秒后重新截取"),
                format!("Retake in {delay} seconds"),
            )
            .into(),
            "",
            false,
            |this, _, cx| this.retake(cx),
        );
        let save_as = row(
            "save-as",
            IconName::FileDown,
            tr("另存为...", "Save as...").into(),
            "⇧⌘S",
            false,
            |this, window, cx| this.save_as(window, cx),
        );
        let line = div()
            .h(px(1.))
            .mx(px(8.))
            .my(px(4.))
            .bg(Theme::get(cx).line);
        ui::panel(cx)
            .w(px(MENU))
            .p(px(4.))
            .flex()
            .flex_col()
            .children([fit, backdrop, long, record, retake])
            .child(line)
            .child(save_as)
    }

    /// The size over the selection. A click on it lets another one be typed.
    fn size(&self, bar_above: bool, cx: &mut Context<Self>) -> Div {
        let area = self.area();
        let Some(sizing) = &self.sizing else {
            let top = if area.y >= LABEL + 2. {
                area.y - LABEL
            } else {
                area.y + 8.
            };
            let can_type = self.reading.is_none();
            let label = div()
                .id("size-label")
                .px(px(6.))
                .rounded(px(4.))
                .bg(rgba(0x18181bcc))
                .text_color(rgba(0xffffffff))
                .text_size(px(11.))
                .line_height(px(18.))
                .child(self.size_label(&self.selection, cx))
                .when(can_type, |label| {
                    label
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(0x18181bff)))
                        .tooltip(|_, cx| {
                            ui::hint_view(tr("输入尺寸", "Set size").into(), "Tab".into(), cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.open_sizing(window, cx)))
                });
            return div()
                .absolute()
                .left(px(area.x.min(self.frame.width - 100.).max(0.)))
                .top(px(top))
                .child(label);
        };
        let theme = Theme::get(cx);
        let field = |id: &'static str, name: &'static str, input: &Entity<TextInput>| {
            div()
                .id(id)
                .flex_1()
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(RADIUS))
                .bg(theme.track)
                .child(div().text_color(theme.muted).child(name))
                .child(input.clone())
        };
        let own = self.selection.width / self.selection.height.max(1.);
        let lock = match self.ratio {
            Some(_) => IconName::Lock,
            None => IconName::LockOpen,
        };
        let lock = IconButton::new("lock", lock, tr("锁定比例", "Lock ratio"))
            .chosen(self.ratio.is_some())
            .on_click(cx.listener(move |this, _, _, cx| {
                let ratio = this.ratio.is_none().then_some(own);
                this.set_ratio(ratio, cx);
            }));
        let ratios = RATIOS
            .into_iter()
            .enumerate()
            .map(|(index, (across, down))| {
                let ratio = across / down;
                let holds = self.ratio.is_some_and(|own| (own - ratio).abs() < 0.001);
                div()
                    .id(("ratio", index))
                    .flex_1()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS - 1.))
                    .text_color(if holds { theme.chosen } else { theme.muted })
                    .when(holds, |choice| choice.bg(theme.track))
                    .when(!holds, |choice| choice.hover(|style| style.bg(theme.hover)))
                    .child(format!("{across}:{down}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_ratio((!holds).then_some(ratio), cx);
                    }))
            });
        let above = !bar_above && area.y >= SIZING.1 + self.top + 8.;
        let top = match above {
            true => area.y - SIZING.1 - 6.,
            false => (area.y + 10.).min(self.frame.height - SIZING.1 - 8.),
        };
        let panel = ui::panel(cx)
            .w(px(SIZING.0))
            .h(px(SIZING.1))
            .p(px(7.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" {
                    let on_width = this
                        .sizing
                        .as_ref()
                        .is_some_and(|sizing| sizing.width.focus_handle(cx).is_focused(window));
                    this.type_into_size(!on_width, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(field("width", tr("宽", "W"), &sizing.width))
                    .child(field("height", tr("高", "H"), &sizing.height))
                    .child(lock),
            )
            .child(div().flex().gap(px(2.)).children(ratios));
        let left = if above { area.x } else { area.x + 10. };
        div()
            .absolute()
            .left(px(left.min(self.frame.width - SIZING.0 - 8.).max(8.)))
            .top(px(top))
            .child(panel)
    }

    /// The selection with the label over it.
    fn labelled_area(&self) -> Rect {
        let area = self.area();
        let label = if area.y >= LABEL + 2. { LABEL } else { 0. };
        Rect::new(area.x, area.y - label, area.width, area.height + label)
    }

    fn bar_place(&self, roomy: bool) -> BarPlace {
        // Text that was read has no second row.
        let second = if self.reading.is_some() {
            0.
        } else {
            ui::second_row(roomy)
        };
        // How wide it is while text is read depends on what is found.
        let width = match &self.reading {
            Some(reading) if reading.slow => 480.,
            Some(_) => 346.,
            None => bar_width(roomy),
        };
        let (room, height) = (self.frame.width, ui::bar_height(roomy));
        let area = self.labelled_area();
        let (left, bar) = match self.bar_at {
            Some(at) => {
                let free = Rect::new(0., self.top, room, self.frame.height - self.top);
                layout::dragged(at, (width, height), second, &area, &free)
            }
            None => {
                let right = (room - area.right()).clamp(8., (room - width - 8.).max(8.));
                let bottom = self.frame.height - layout::GAP;
                let bar = layout::bar(&area, self.top, bottom, height, second);
                (room - right - width, bar)
            }
        };
        BarPlace {
            left,
            y: bar.y,
            width,
            second_above: bar.second_above,
        }
    }

    fn translation(&self, roomy: bool, cx: &mut Context<Self>) -> Option<Div> {
        let reading = self.reading.as_ref()?;
        let theme = Theme::get(cx);
        let content = match &reading.translation {
            _ if reading.translating => div()
                .text_color(theme.muted)
                .child(tr("正在翻译", "Translating")),
            Some(Ok(text)) => {
                let copied = text.clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_initial()
                    .min_h_0()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("translation")
                            .flex_initial()
                            .min_h_0()
                            .overflow_y_scroll()
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .child(text.clone()),
                    )
                    .child(
                        div().flex().flex_none().justify_end().child(
                            ui::text_button(
                                "copy-translation",
                                tr("复制", "Copy"),
                                ui::Weight::Plain,
                                cx,
                            )
                            .on_click(move |_, _, cx| {
                                leave(cx);
                                copy_text(&copied, cx);
                            }),
                        ),
                    )
            }
            Some(Err(reason)) => div().text_color(theme.muted).child(reason.clone()),
            None => return None,
        };
        let area = self.area();
        let bottom = self.frame.height - layout::GAP;
        let bar = (self.bar_place(roomy).y, ui::bar_height(roomy));
        let room = layout::room(&self.labelled_area(), bar, self.top, bottom);
        let panel = ui::panel(cx)
            .absolute()
            .flex()
            .flex_col()
            .overflow_hidden()
            .p(px(12.))
            .child(content);
        // Beside the selection rather than over the text in it.
        let covers = room.upwards && room.y > area.y;
        let (left, right) = (area.x - 16., self.frame.width - area.right() - 16.);
        if covers && left.max(right) >= 300. {
            let width = left.max(right).min(420.);
            let x = if right >= left {
                area.right() + layout::GAP
            } else {
                area.x - layout::GAP - width
            };
            let y = area.y.max(self.top + layout::GAP);
            // A bar wider than the selection reaches into this side.
            let end = if bar.0 - y > 200. {
                bar.0 - layout::GAP
            } else {
                bottom
            };
            return Some(
                panel
                    .left(px(x))
                    .top(px(y))
                    .w(px(width))
                    .max_h(px((end - y).min(520.))),
            );
        }
        let width = area.width.clamp(280., 560.).min(self.frame.width - 16.);
        let panel = panel
            .left(px(area.x.min(self.frame.width - width - 8.).max(8.)))
            .w(px(width))
            .max_h(px(room.height.min(420.)));
        Some(if room.upwards {
            panel.bottom(px(self.frame.height - room.y))
        } else {
            panel.top(px(room.y))
        })
    }
}

fn bar_width(roomy: bool) -> f32 {
    toolbar::width(ACTIONS.0, ACTIONS.1, roomy) + copy_width(roomy) + 4.
}

const fn copy_width(roomy: bool) -> f32 {
    if roomy { 76. } else { 56. }
}

/// The nearest area of whole pixels.
fn rounded(area: &Rect) -> Rect {
    let (left, top) = (area.x.round(), area.y.round());
    let (right, bottom) = (area.right().round(), area.bottom().round());
    Rect::new(left, top, right - left, bottom - top)
}

fn direction(key: &str) -> (f32, f32) {
    match key {
        "left" => (-1., 0.),
        "right" => (1., 0.),
        "up" => (0., -1.),
        _ => (0., 1.),
    }
}

fn everything(reading: &Reading) -> Option<(Place, Place)> {
    let lines = reading.lines.as_ref()?;
    let first = lines.iter().position(|line| !line.units.is_empty())?;
    let last = lines.iter().rposition(|line| !line.units.is_empty())?;
    let end = Place {
        line: last,
        unit: lines[last].units.len() - 1,
    };
    Some((
        Place {
            line: first,
            unit: 0,
        },
        end,
    ))
}

/// Closes the overlays once the current event is done with them.
fn leave(cx: &mut App) {
    cx.defer(close_all);
}

fn copy_text(text: &str, cx: &mut App) {
    match pasteboard::copy_text(text) {
        Ok(()) => notice::show(tr("已复制文字", "Text copied"), cx),
        Err(error) => output::failed(tr("未能复制文字", "Couldn’t copy the text"), &error, cx),
    }
}

pub fn size_label(width: f32, height: f32, scale: f32, cx: &App) -> String {
    let unit = if Snipeek::get(cx).settings.pixels {
        1.
    } else {
        scale
    };
    format!("{} × {}", short(width / unit), short(height / unit))
}

/// A length with one place after the point, when there is something in it.
fn short(value: f32) -> String {
    let value = (value * 10.).round() / 10.;
    match value.fract() {
        0. => format!("{value:.0}"),
        _ => format!("{value:.1}"),
    }
}

fn contrast_label(ratio: f32) -> String {
    let level = match legibility(ratio) {
        Legibility::Aaa => "AAA",
        Legibility::Aa => "AA",
        Legibility::LargeOnly => tr("仅大字", "Large only"),
        Legibility::Fail => tr("看不清", "Hard to read"),
    };
    format!("{ratio:.2} · {level}")
}

/// A small label in the color of measurements.
fn tag(text: String, left: f32, top: f32, cx: &App) -> Div {
    let theme = Theme::get(cx);
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .px(px(5.))
        .rounded(px(3.))
        .bg(theme.accent)
        .text_color(theme.on_accent)
        .text_size(px(11.))
        .line_height(px(16.))
        .child(SharedString::from(text))
}

fn paint_gap(gap: &Gap, at: At, zoom: f32, color: gpui::Hsla, window: &mut Window) {
    let mut line = |x: f32, y: f32, width: f32, height: f32| {
        let mut bounds = place(&Rect::new(x, y, width, height), Point::default(), zoom);
        bounds.size.width = bounds.size.width.max(px(1.));
        bounds.size.height = bounds.size.height.max(px(1.));
        window.paint_quad(fill(bounds, color));
    };
    let (left, right) = (gap.left as f32, gap.right as f32);
    let (top, bottom) = (gap.top as f32, gap.bottom as f32);
    let (x, y, tick) = (at.x.floor(), at.y.floor(), 4. / zoom);
    line(left, y, right - left, 0.);
    line(x, top, 0., bottom - top);
    line(left, y - tick, 0., tick * 2.);
    line(right - 1., y - tick, 0., tick * 2.);
    line(x - tick, top, tick * 2., 0.);
    line(x - tick, bottom - 1., tick * 2., 0.);
}

/// The frame around what is captured. It lies outside, where it hides nothing of it, or inside at
/// the edges of the screen.
fn paint_selection(area: Bounds<Pixels>, screen: Bounds<Pixels>, window: &mut Window) {
    let line = px(FRAME.0);
    let frame = quad(
        area.dilate(line).intersect(&screen),
        px(0.),
        gpui::transparent_black(),
        line,
        theme::FRAME,
        BorderStyle::Solid,
    );
    window.paint_quad(frame);
}

/// Shows which code it is that the panel tells about.
fn paint_code(area: Bounds<Pixels>, window: &mut Window) {
    window.paint_quad(quad(
        area.dilate(px(6.)),
        px(6.),
        gpui::transparent_black(),
        px(2.),
        theme::FRAME,
        BorderStyle::Solid,
    ));
}

fn paint_grip(at: Point<Pixels>, window: &mut Window) {
    let side = px(FRAME.1);
    let grip = quad(
        Bounds::new(at - point(side / 2., side / 2.), size(side, side)),
        side / 2.,
        theme::FRAME,
        px(1.5),
        rgba(0xffffffff),
        BorderStyle::Solid,
    );
    window.paint_quad(grip);
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let roomy = touch::is_roomy(window);
        let theme = Theme::get(cx);
        let (zoom, whole) = (self.zoom(), self.whole());
        // An input method shows its candidates in a window of its own, which has to be on top.
        if self.lowered != (self.editor.is_typing() || self.editor.fonts().is_some()) {
            self.lowered = !self.lowered;
            let _ = panel::lower_for_typing(window, self.lowered);
        }
        let lit = match self.phase {
            Phase::Picking if self.mode == Mode::Measure => None,
            Phase::Picking => {
                let target = self.target().filter(|_| self.hovered);
                target.map(|target| self.glide.toward(target, window, cx))
            }
            Phase::Drawing { from } => Some(self.drawn(from)),
            Phase::Selected => Some(self.selection),
        };
        if self.phase != Phase::Picking {
            self.glide.forget();
        }
        // The shade falls on the picture, which is there at once.
        let age = self.opened.elapsed();
        let fallen = match cx.reduce_motion() || age >= motion::QUICK {
            true => 1.,
            false => {
                window.request_animation_frame();
                motion::ease(age.as_secs_f32() / motion::QUICK.as_secs_f32())
            }
        };
        let shade = Rgba {
            a: SHADE.a * fallen,
            ..SHADE
        };
        let shaded = self.mode != Mode::Measure;
        let picture = self.editor.picture(zoom, window, cx);
        let surface = self.surface.clone();
        let (phase, selection) = (self.phase, self.selection);
        let chosen: Vec<Rect> = self
            .reading
            .as_ref()
            .and_then(|reading| {
                let (from, to) = reading.chosen.filter(|(from, to)| from != to)?;
                Some(rects_between(reading.lines.as_ref()?, from, to))
            })
            .unwrap_or_default();
        let found: Vec<Rect> = self
            .reading
            .iter()
            .flat_map(|reading| reading.lines.iter().flatten())
            .map(|line| line.rect)
            .collect();
        let codes: Vec<Rect> = match self.menu {
            Some(Menu::Codes) => self.codes.found.iter().map(|code| code.rect).collect(),
            _ => Vec::new(),
        };
        let show_handles = phase == Phase::Selected && self.reading.is_none();
        let measuring = self.mode == Mode::Measure && self.hovered;
        let hover_gap = measuring
            .then(|| {
                self.measured_from
                    .is_none()
                    .then(|| self.gap_at(self.mouse))
            })
            .flatten()
            .flatten();
        let mut gaps: Vec<(Gap, At)> = hover_gap.iter().map(|gap| (*gap, self.mouse)).collect();
        let mut areas: Vec<Rect> = self
            .measured_from
            .iter()
            .map(|from| Rect::from_corners(*from, self.mouse))
            .collect();
        for kept in &self.kept {
            match kept {
                Kept::Gap(gap, at) => gaps.push((*gap, *at)),
                Kept::Area(area) => areas.push(*area),
            }
        }
        let tags: Vec<Div> = gaps
            .iter()
            .map(|(gap, at)| {
                let text = size_label(gap.width() as f32, gap.height() as f32, self.scale(), cx);
                let left = (at.x * zoom + 8.).min(self.frame.width - 90.);
                tag(text, left, (at.y * zoom - 22.).max(2.), cx)
            })
            .chain(areas.iter().map(|area| {
                let text = self.size_label(area, cx);
                let left = (area.x * zoom).min(self.frame.width - 90.);
                tag(text, left, (area.y * zoom - 20.).max(2.), cx)
            }))
            .collect();
        let accent = theme.accent;
        let view = cx.entity();
        let painting = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |screen, hitbox, window, cx| {
                touch::follow(&view, hitbox, window);
                let origin = Point::default();
                surface.paint(origin, zoom, window);
                picture.paint(lit.unwrap_or(whole), origin, zoom, window, cx);
                if shaded {
                    let lit: Vec<Rect> = lit.into_iter().collect();
                    for part in snipeek_core::render::shaded_parts(whole, &lit) {
                        window.paint_quad(fill(place(&part, origin, zoom), shade));
                    }
                }
                for line in found {
                    let bounds = place(&line, origin, zoom);
                    let under = Bounds::new(
                        point(bounds.left(), bounds.bottom()),
                        size(bounds.size.width, px(1.)),
                    );
                    window.paint_quad(fill(under, rgba(0x2563ebcc)));
                }
                for part in chosen {
                    window.paint_quad(fill(place(&part, origin, zoom), rgba(0x2563eb55)));
                }
                for code in codes {
                    paint_code(place(&code, origin, zoom), window);
                }
                if let Some(lit) = lit {
                    paint_selection(place(&lit, origin, zoom), screen, window);
                }
                if show_handles {
                    for handle in Handle::CORNERS_AND_SIDES {
                        let at = handle.position(&selection);
                        paint_grip(point(px(at.x * zoom), px(at.y * zoom)), window);
                    }
                }
                for (gap, at) in &gaps {
                    paint_gap(gap, *at, zoom, accent, window);
                }
                for area in &areas {
                    let bounds = place(area, origin, zoom);
                    window.paint_quad(fill(bounds, accent.opacity(0.12)));
                    window.paint_quad(gpui::outline(bounds, accent, BorderStyle::Solid));
                }
            },
        );
        // Drawing and choosing text leave the controls in place, and pass under them.
        let is_changing = matches!(self.drag, Some(Drag::Move { .. } | Drag::Resize { .. }));
        if !is_changing && phase == Phase::Selected && self.reading.is_none() {
            self.look_for_codes(cx);
        }
        let dragging = self.drag.is_some() || self.editor.is_dragging();
        let panels = !is_changing && phase == Phase::Selected;
        let place = self.bar_place(roomy);
        let bar_above = place.y < self.area().y;
        let label = (phase == Phase::Selected).then(|| over(self.size(bar_above, cx), !dragging));
        let size = gpui::size(px(self.frame.width), px(self.frame.height));
        let dropper = self.editor.loupe(Point::default(), zoom, size, cx);
        let is_drawing = self.editor.tool().is_some_and(|tool| tool != Tool::Select);
        let has_cross = phase != Phase::Selected
            || self.editor.is_picking_color()
            || (is_drawing && self.selection.contains(self.mouse));
        let cursor = match has_cross {
            true => CursorStyle::Crosshair,
            false => CursorStyle::Arrow,
        };
        let past = panels.then(|| self.past_bar(roomy, cx)).flatten();
        div()
            .size_full()
            .relative()
            // Around a capture whose screen is gone there is nothing to see.
            .when(self.past.is_alone(), |root| root.bg(NOTHING))
            .track_focus(&self.focus)
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| {
                    touch::by_mouse();
                    this.mouse_down(event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| this.back(window, cx)),
            )
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .on_key_down(cx.listener(Self::key_down))
            .child(painting.absolute().size_full())
            .children(self.editor.keyboard(cx))
            .children(tags)
            .children(label)
            .children(past.map(|past| motion::appear(past, "past", -6.)))
            .when(panels, |root| {
                let bars = self.bars(roomy, cx);
                let translation = self.translation(roomy, cx);
                let away = if place.second_above { 6. } else { -6. };
                let parts = [("bar", 6.), ("looks", away), ("panel", away)];
                let bars = bars
                    .into_iter()
                    .zip(parts)
                    .filter_map(|(part, (id, rise))| {
                        Some(motion::appear(over(part?, !dragging), id, rise))
                    });
                root.children(bars).children(
                    translation.map(|panel| {
                        motion::appear(over(panel, !dragging), "translation-panel", 6.)
                    }),
                )
            })
            .children(dropper)
            // The keyboard is out of reach of a finger that wants to leave, and measuring goes on
            // until it is ended.
            .when(
                phase == Phase::Picking && (touch::is_recent() || self.is_measuring()),
                |root| {
                    let close = IconButton::new("leave", IconName::X, tr("关闭", "Close"))
                        .on_click(|_, _, cx| leave(cx));
                    let past = (touch::is_recent() && self.has_past()).then(|| {
                        let hint = tr("历史截图", "Past captures");
                        IconButton::new("past", IconName::History, hint)
                            .keys(",")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.go_through_past(true, window, cx);
                            }))
                    });
                    let bar = ui::panel(cx).p(px(3.)).flex().children(past).child(close);
                    let place = div()
                        .absolute()
                        .right(px(16.))
                        .top(px(self.top + 16.))
                        .child(bar);
                    root.child(over(place, true))
                },
            )
            .when(phase != Phase::Selected && self.hovered, |root| {
                root.child(self.loupe(cx))
            })
    }
}

/// Keeps clicks on a panel away from the picture behind it, and all of the mouse if it `blocks`.
fn over(panel: Div, blocks: bool) -> Div {
    panel
        .when(blocks, |panel| panel.occlude())
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
}

impl Overlay {
    pub fn lose_mouse(&mut self, cx: &mut Context<Self>) {
        self.hovered = false;
        cx.notify();
    }

    pub fn display_id(&self) -> u32 {
        self.display_id
    }
}

impl Canvas for Overlay {
    fn stroke(&mut self) -> &mut Stroke {
        &mut self.stroke
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A finger is nowhere before it comes down.
        let come = MouseMoveEvent {
            position: event.position,
            ..Default::default()
        };
        self.mouse_move(&come, window, cx);
        self.mouse_down(event, window, cx);
    }

    fn go(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse_move(event, window, cx);
    }

    fn release(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse_up(event, window, cx);
    }

    fn give_up(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        (self.drag, self.measured_from) = (None, None);
        if matches!(self.phase, Phase::Drawing { .. }) {
            // An earlier capture still has the selection it came with.
            self.phase = match self.past.is_shown() {
                true => Phase::Selected,
                false => Phase::Picking,
            };
        }
        self.editor.give_up(cx);
        cx.notify();
    }
}

/// Used by the settings, which show the same formats.
pub fn format_name(format: ColorFormat) -> &'static str {
    match format {
        ColorFormat::Hex => "HEX",
        ColorFormat::Rgb => "RGB",
        ColorFormat::Hsl => "HSL",
        ColorFormat::Oklch => "OKLCH",
    }
}

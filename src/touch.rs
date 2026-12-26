//! Fingers instead of the mouse. GPUI makes clicks and scrolling of them. On pictures, where
//! dragging draws, a finger does what the mouse does.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, Context, DispatchPhase, Entity, Hitbox, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, PlatformInput, Point, Render,
    Task, TouchDragEvent, TouchEvent, TouchId, TouchPhase, Window, WindowId, point, px,
};
use snipeek_platform::panel;
use snipeek_platform::touch::{self, Phase, Touch};

type At = snipeek_core::Point;

/// How far a finger that rests may drift, in points.
const DRIFT: f32 = 6.;
const HOLD: Duration = Duration::from_millis(500);
/// How soon and how near a second tap has to follow to belong to the first.
const DOUBLE: (Duration, f32) = (Duration::from_millis(400), 24.);

thread_local! {
    /// Where on the screen the finger is, or the middle of two.
    static FINGER: Cell<Option<At>> = const { Cell::new(None) };
    /// Whether the last press on a picture came from a finger.
    static RECENT: Cell<bool> = const { Cell::new(false) };
    static ROOMY: RefCell<HashSet<WindowId>> = RefCell::default();
    static NOW_ROOMY: Cell<bool> = const { Cell::new(false) };
}

/// Lets a window be used with fingers.
pub fn listen(window: &Window, cx: &App) {
    let (handle, app) = (window.window_handle(), cx.to_async());
    let listening = touch::listen(window, move |touch, on_screen| {
        // Fails when the window has closed under the finger.
        let _ = app.clone().update_window(handle, |_, window, cx| {
            dispatch(touch, on_screen, window, cx);
        });
    });
    if let Err(error) = listening {
        eprintln!("a window cannot be used with fingers: {error:#}");
    }
}

pub fn dispatch(touch: Touch, on_screen: At, window: &mut Window, cx: &mut App) {
    FINGER.set(Some(on_screen));
    RECENT.set(true);
    let at = touch.at();
    let position = point(px(at.x), px(at.y));
    let (phase, event) = match touch {
        Touch::One { id, phase, .. } => {
            let event = TouchEvent {
                id: TouchId(id),
                phase: in_gpui(phase),
                position,
                predicted_position: None,
                force: None,
            };
            (phase, PlatformInput::Touch(event))
        }
        Touch::Two { phase, spread, .. } => {
            let event = PinchEvent {
                position,
                delta: spread - 1.,
                modifiers: Modifiers::default(),
                phase: in_gpui(phase),
            };
            (phase, PlatformInput::Pinch(event))
        }
    };
    window.dispatch_event(event, cx);
    if matches!(phase, Phase::Ended | Phase::Cancelled) {
        FINGER.set(None);
    }
}

fn in_gpui(phase: Phase) -> TouchPhase {
    match phase {
        Phase::Started => TouchPhase::Started,
        Phase::Moved => TouchPhase::Moved,
        Phase::Ended => TouchPhase::Ended,
        Phase::Cancelled => TouchPhase::Cancelled,
    }
}

/// Where the finger is, or else the mouse, in points from the top left of the main display.
pub fn pointer() -> At {
    FINGER
        .get()
        .unwrap_or_else(|| panel::mouse().unwrap_or_default())
}

/// Whether what happens now comes from a finger.
pub fn is_down() -> bool {
    FINGER.get().is_some()
}

/// Notes a press of the real mouse.
pub fn by_mouse() {
    RECENT.set(false);
}

pub fn is_recent() -> bool {
    RECENT.get()
}

/// Gives the controls of a window the size that fingers need, or the usual one. It is chosen when
/// they come up and not changed under the finger.
pub fn set_roomy(roomy: bool, window: &Window) {
    let id = window.window_handle().window_id();
    ROOMY.with_borrow_mut(|windows| match roomy {
        true => windows.insert(id),
        false => windows.remove(&id),
    });
}

pub fn is_roomy(window: &Window) -> bool {
    let id = window.window_handle().window_id();
    ROOMY.with_borrow(|windows| windows.contains(&id))
}

/// Tells the controls that are drawn next, all of this window, which size to have.
pub fn begin(window: &Window) {
    NOW_ROOMY.set(is_roomy(window));
}

pub fn now_roomy() -> bool {
    NOW_ROOMY.get()
}

/// The finger on a picture.
#[derive(Default)]
pub struct Stroke {
    down: Option<Down>,
    last: Option<(Instant, Point<Pixels>, usize)>,
    _hold: Option<Task<()>>,
}

struct Down {
    position: Point<Pixels>,
    on_screen: At,
    clicks: usize,
    moved: bool,
}

impl Stroke {
    pub fn is_down(&self) -> bool {
        self.down.is_some()
    }

    fn start(&mut self, position: Point<Pixels>, now: Instant) -> usize {
        let near = |other: Point<Pixels>| (other - position).magnitude() < f64::from(DOUBLE.1);
        let clicks = match self.last {
            Some((time, place, count)) if now - time < DOUBLE.0 && near(place) => count + 1,
            _ => 1,
        };
        self.down = Some(Down {
            position,
            on_screen: pointer(),
            clicks,
            moved: false,
        });
        clicks
    }

    /// Whether the finger has gone far enough to mean it.
    fn go(&mut self) -> bool {
        let Some(down) = &mut self.down else {
            return false;
        };
        down.moved |= down.on_screen.distance(pointer()) > DRIFT;
        down.moved
    }

    /// Where the finger was lifted. One that only drifted counts as where it came down.
    fn end(&mut self, position: Point<Pixels>, now: Instant) -> Option<(Point<Pixels>, usize)> {
        let down = self.down.as_ref()?;
        self.last = (!down.moved).then_some((now, down.position, down.clicks));
        let place = if down.moved { position } else { down.position };
        Some((place, down.clicks))
    }
}

/// A view with a picture on which a finger does what the mouse does.
pub trait Canvas: Render + Sized {
    fn stroke(&mut self) -> &mut Stroke;
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>);
    fn go(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>);
    fn release(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>);
    /// Undoes a press that was not meant.
    fn give_up(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// What the right mouse button is for. Nothing by default.
    fn hold(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }
}

/// Sends the finger to the picture under `hitbox`, while it is painted.
pub fn follow<V: Canvas>(view: &Entity<V>, hitbox: Hitbox, window: &mut Window) {
    let view = view.downgrade();
    window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        if event.phase == TouchPhase::Started {
            if !hitbox.is_hovered(window) {
                return;
            }
            // This is how the finger is claimed.
            window.prevent_default();
        }
        let _ = view.update(cx, |view, cx| told(view, event, window, cx));
    });
}

fn told<V: Canvas>(view: &mut V, event: &TouchDragEvent, window: &mut Window, cx: &mut Context<V>) {
    let modifiers = Modifiers::default();
    match event.phase {
        TouchPhase::Started => {
            let click_count = view.stroke().start(event.position, Instant::now());
            let press = MouseDownEvent {
                button: MouseButton::Left,
                position: event.position,
                modifiers,
                click_count,
                first_mouse: false,
            };
            view.press(&press, window, cx);
            view.stroke()._hold = Some(cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(HOLD).await;
                let _ = view.update_in(cx, |view, window, cx| {
                    let down = view.stroke().down.as_ref().filter(|down| !down.moved);
                    let Some(position) = down.map(|down| down.position) else {
                        return;
                    };
                    if view.hold(position, window, cx) {
                        view.give_up(window, cx);
                        view.stroke().down = None;
                    }
                });
            }));
        }
        TouchPhase::Moved => {
            if view.stroke().go() {
                let go = MouseMoveEvent {
                    position: event.position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers,
                };
                view.go(&go, window, cx);
            }
        }
        TouchPhase::Ended => {
            if let Some((position, click_count)) = view.stroke().end(event.position, Instant::now())
            {
                let release = MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers,
                    click_count,
                };
                view.release(&release, window, cx);
            }
            view.stroke().down = None;
        }
        TouchPhase::Cancelled => {
            if view.stroke().down.take().is_some() {
                view.give_up(window, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    #[test]
    fn two_taps_in_one_place_are_a_double_click() {
        let (mut stroke, start) = (Stroke::default(), Instant::now());
        let later = |ms| start + Duration::from_millis(ms);
        FINGER.set(Some(At::new(10., 10.)));
        assert_eq!(stroke.start(at(10., 10.), later(0)), 1);
        assert_eq!(stroke.end(at(12., 10.), later(60)), Some((at(10., 10.), 1)));
        assert_eq!(stroke.start(at(18., 10.), later(200)), 2);
        stroke.end(at(18., 10.), later(260));
        // Too late, and too far away.
        assert_eq!(stroke.start(at(18., 10.), later(900)), 1);
        stroke.end(at(18., 10.), later(960));
        assert_eq!(stroke.start(at(90., 10.), later(1000)), 1);
        FINGER.set(None);
    }

    #[test]
    fn a_finger_that_drifts_has_not_moved() {
        let (mut stroke, now) = (Stroke::default(), Instant::now());
        FINGER.set(Some(At::new(0., 0.)));
        stroke.start(at(0., 0.), now);
        FINGER.set(Some(At::new(4., 0.)));
        assert!(!stroke.go());
        FINGER.set(Some(At::new(9., 0.)));
        assert!(stroke.go());
        // Once on its way, it may come back.
        FINGER.set(Some(At::new(1., 0.)));
        assert!(stroke.go());
        assert_eq!(stroke.end(at(1., 0.), now), Some((at(1., 0.), 1)));
        assert_eq!(stroke.start(at(1., 0.), now), 1);
        FINGER.set(None);
    }
}

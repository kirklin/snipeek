//! Areas that the mouse or a finger takes hold of, as a slider or what a toolbar is dragged by.

use std::rc::Rc;

use gpui::{
    App, Bounds, Canvas, DispatchPhase, ElementId, HitboxBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, TouchDragEvent, TouchPhase, Window, canvas,
};

/// Where in the area one is, each side from 0 to 1, and whether it was let go there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub done: bool,
}

/// Lies over what it is for, and stays with the mouse until that is let go.
pub fn scrub(
    id: impl Into<ElementId>,
    set: impl Fn(Spot, &mut Window, &mut App) + 'static,
) -> Canvas<impl Sized> {
    hold(id, move |at, moment, bounds, window, cx| {
        let part = |at: Pixels, from: Pixels, length: Pixels| {
            ((at - from).as_f32() / length.as_f32().max(1.)).clamp(0., 1.)
        };
        let spot = Spot {
            x: part(at.x, bounds.left(), bounds.size.width),
            y: part(at.y, bounds.top(), bounds.size.height),
            done: moment == Moment::Up,
        };
        set(spot, window, cx);
    })
}

/// What the mouse or a finger does that has taken hold of something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Down { clicks: usize },
    Move,
    Up,
}

/// Tells where the mouse or a finger is from when it is put down on an area until it is let go,
/// wherever that happens.
pub fn hold(
    id: impl Into<ElementId>,
    tell: impl Fn(Point<Pixels>, Moment, Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> Canvas<impl Sized> {
    let id = id.into();
    canvas(
        move |bounds, window, cx| {
            let held = window.use_keyed_state(id, cx, |_, _| false);
            (window.insert_hitbox(bounds, HitboxBehavior::Normal), held)
        },
        move |bounds, (hitbox, held), window, _| {
            let tell = Rc::new(tell);
            let tell = move |at, moment, window: &mut Window, cx: &mut App| {
                tell(at, moment, bounds, window, cx);
                cx.stop_propagation();
            };
            let (over, holds, says) = (hitbox.clone(), held.clone(), tell.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                let is_meant = phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && over.is_hovered(window);
                if is_meant {
                    holds.write(cx, true);
                    // What has the keyboard keeps it.
                    window.prevent_default();
                    let clicks = event.click_count;
                    says(event.position, Moment::Down { clicks }, window, cx);
                }
            });
            // Everything after goes here first, wherever it happens.
            let (holds, says) = (held.clone(), tell.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && *holds.read(cx) {
                    if event.pressed_button == Some(MouseButton::Left) {
                        says(event.position, Moment::Move, window, cx);
                    } else {
                        // It was let go where nobody could see it.
                        holds.write(cx, false);
                        says(event.position, Moment::Up, window, cx);
                    }
                }
            });
            let (holds, says) = (held.clone(), tell.clone());
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && *holds.read(cx) {
                    holds.write(cx, false);
                    says(event.position, Moment::Up, window, cx);
                }
            });
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                match event.phase {
                    TouchPhase::Started => {
                        if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                            window.prevent_default();
                            held.write(cx, true);
                            tell(event.position, Moment::Down { clicks: 1 }, window, cx);
                        }
                    }
                    _ if phase != DispatchPhase::Capture || !*held.read(cx) => {}
                    TouchPhase::Moved => tell(event.position, Moment::Move, window, cx),
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        held.write(cx, false);
                        tell(event.position, Moment::Up, window, cx);
                    }
                }
            });
        },
    )
}

//! The mouse, turned and moved for the user.

use std::ffi::{CStr, c_char, c_void};
use std::sync::{LazyLock, Mutex};

use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGAssociateMouseAndMouseCursorPosition, CGEvent, CGEventField, CGEventSource,
    CGEventSourceStateID, CGEventTapLocation, CGScrollEventUnit, CGWarpMouseCursorPosition,
};
use snipeek_core::Point;

use crate::elements;
use crate::windows::WindowInfo;

/// The mouse of a trial.
#[derive(Clone, Copy)]
struct Own {
    at: Point,
    /// How far its wheel was turned, in points.
    turned: i32,
    /// Whether windows ignore what does not come from the mouse, as those of some apps do.
    is_ignored: bool,
}

static OWN: Mutex<Option<Own>> = Mutex::new(None);

/// Leaves the mouse of the system alone from now on and uses one at this place, for trials.
pub fn use_own(at: Point) {
    let mut own = OWN.lock().unwrap();
    let before = own.unwrap_or(Own {
        at,
        turned: 0,
        is_ignored: false,
    });
    *own = Some(Own { at, ..before });
}

/// Makes the windows of a trial ignore what does not come from its mouse.
pub fn ignore_own() {
    if let Some(own) = OWN.lock().unwrap().as_mut() {
        own.is_ignored = true;
    }
}

/// How far the wheel of the mouse for trials was turned so far.
pub fn own_turned() -> i32 {
    OWN.lock().unwrap().map_or(0, |own| own.turned)
}

/// Whether `scroll` has an effect. It needs accessibility access.
pub fn can_scroll() -> bool {
    OWN.lock().unwrap().is_some() || elements::has_permission()
}

/// Where the mouse is, in points from the top left of the main display.
pub fn mouse() -> Point {
    if let Some(own) = *OWN.lock().unwrap() {
        return own.at;
    }
    let at = CGEvent::location(CGEvent::new(None).as_deref());
    Point::new(at.x as f32, at.y as f32)
}

/// Scrolls what is under the mouse down by some points.
pub fn scroll(points: i32) {
    if let Some(own) = OWN.lock().unwrap().as_mut() {
        own.turned += points;
        return;
    }
    CGEvent::post(CGEventTapLocation::HIDEventTap, wheel(points).as_deref());
}

/// Scrolls a window at a place on the screen down by some points, wherever the mouse is. Not every
/// app takes this.
pub fn scroll_window(window: &WindowInfo, at: Point, points: i32) {
    if let Some(own) = OWN.lock().unwrap().as_mut() {
        own.turned += if own.is_ignored { 0 } else { points };
        return;
    }
    CGEvent::post_to_pid(window.pid, for_window(window, at, points).as_deref());
}

/// What `scroll_window` sends. The system fills in the window only for what comes from the mouse.
#[doc(hidden)]
pub fn for_window(window: &WindowInfo, at: Point, points: i32) -> Option<CFRetained<CGEvent>> {
    /// Where AppKit reads the number of the window. Not in the headers of the system.
    const WINDOW: CGEventField = CGEventField(51);
    let place = (*SET_PLACE)?;
    let event = wheel(points)?;
    let point = |x: f32, y: f32| CGPoint::new(f64::from(x), f64::from(y));
    CGEvent::set_location(Some(&event), point(at.x, at.y));
    for field in [
        WINDOW,
        CGEventField::MouseEventWindowUnderMousePointer,
        CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent,
    ] {
        CGEvent::set_integer_value_field(Some(&event), field, i64::from(window.id));
    }
    let (x, y) = (at.x - window.frame.x, at.y - window.frame.y);
    // SAFETY: The event is alive, and the function is the one its type describes.
    unsafe { place(&event, point(x, y)) };
    Some(event)
}

type SetPlace = unsafe extern "C" fn(&CGEvent, CGPoint);

/// Sets where in its window an event is, from the top left. Looked up while running, since it is
/// not in the headers and a system may come without it.
static SET_PLACE: LazyLock<Option<SetPlace>> = LazyLock::new(|| {
    const NAME: &CStr = c"CGEventSetWindowLocation";
    const EVERYWHERE: *mut c_void = -2isize as *mut c_void;
    unsafe extern "C" {
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    // SAFETY: The name ends with a zero. The function has had this shape since it exists.
    unsafe {
        let found = dlsym(EVERYWHERE, NAME.as_ptr());
        (!found.is_null()).then(|| std::mem::transmute::<*mut c_void, SetPlace>(found))
    }
});

/// The event stays where the mouse is, since the system would move the mouse to any other place.
fn wheel(points: i32) -> Option<CFRetained<CGEvent>> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    // The system ignores the real mouse and keyboard for a quarter of a second after each event
    // unless told not to. While a page scrolls, that would be all the time.
    CGEventSource::set_local_events_suppression_interval(source.as_deref(), 0.);
    CGEvent::new_scroll_wheel_event2(
        source.as_deref(),
        CGScrollEventUnit::Pixel,
        1,
        -points,
        0,
        0,
    )
}

/// Puts the mouse at a point on the screen, as for moving it by single pixels with the keyboard.
pub fn move_mouse(to: Point) {
    if let Some(own) = OWN.lock().unwrap().as_mut() {
        own.at = to;
        return;
    }
    CGWarpMouseCursorPosition(CGPoint::new(f64::from(to.x), f64::from(to.y)));
    // Without this the mouse would not follow the hand for a quarter of a second.
    CGAssociateMouseAndMouseCursorPosition(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_leaves_the_mouse_and_the_keyboard_to_the_user() {
        let event = wheel(120);
        let at = CGEvent::location(event.as_deref());
        let mouse = CGEvent::location(CGEvent::new(None).as_deref());
        let away = (at.x - mouse.x).abs() + (at.y - mouse.y).abs();
        // The mouse may be moving during the test.
        assert!(away < 50., "{at:?} is not at {mouse:?}");
        let source = CGEvent::new_source_from_event(event.as_deref());
        assert!(source.is_some());
        let held_back = CGEventSource::local_events_suppression_interval(source.as_deref());
        assert_eq!(held_back, 0.);
    }
}

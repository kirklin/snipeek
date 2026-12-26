//! Turning the wheel for the user while a long page is captured.

use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventTapLocation, CGScrollEventUnit, CGWarpMouseCursorPosition,
};
use snipeek_core::Point;

/// Scrolls what is under a point on the screen down by some points. Needs accessibility access.
pub fn scroll(at: Point, points: i32) {
    let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, -points, 0, 0);
    let at = CGPoint::new(f64::from(at.x), f64::from(at.y));
    CGEvent::set_location(event.as_deref(), at);
    CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
}

/// Puts the mouse at a point on the screen, as for moving it by single pixels with the keyboard.
pub fn move_mouse(to: Point) {
    CGWarpMouseCursorPosition(CGPoint::new(f64::from(to.x), f64::from(to.y)));
}

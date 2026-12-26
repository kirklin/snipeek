//! The buttons, fields and groups inside a window, for snapping a selection to them.

use std::ptr::NonNull;

use objc2_application_services::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType,
    kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGSize,
};
use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};
use snipeek_core::{Point, Rect};

/// Apps that do not answer must not hold up the selection.
const PATIENCE: f32 = 0.15;
const DEEPEST: usize = 24;

pub fn has_permission() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Whether System Settings calls this permission "System & App Protection Override", as macOS 27
/// does. There, "Accessibility" is another page, meant for tools such as screen readers.
pub fn is_called_override() -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: 27,
        minorVersion: 0,
        patchVersion: 0,
    })
}

/// Shows the system's request for accessibility access unless it is given already.
pub fn request_permission() -> bool {
    // SAFETY: The key is a constant of the system and takes a boolean.
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()))
    }
}

/// The frames of the elements of an app at a point on the screen, the innermost first. Works for
/// windows that are covered by others. Call it off the main thread.
pub fn at(pid: i32, point: Point) -> Vec<Rect> {
    if !has_permission() {
        return Vec::new();
    }
    let mut frames: Vec<Rect> = Vec::new();
    // SAFETY: The accessibility functions are given valid places to write to, and what they hand
    // over is owned by the caller.
    unsafe {
        let app = AXUIElement::new_application(pid);
        app.set_messaging_timeout(PATIENCE);
        let mut found = std::ptr::null();
        app.copy_element_at_position(point.x, point.y, NonNull::from(&mut found));
        let mut element =
            NonNull::new(found.cast_mut()).map(|found| CFRetained::<AXUIElement>::from_raw(found));
        for _ in 0..DEEPEST {
            let Some(current) = element else { break };
            if let Some(frame) = frame(&current)
                && !frame.is_empty()
                && frame.contains(point)
                && frames.last() != Some(&frame)
            {
                frames.push(frame);
            }
            element = attribute(&current, "AXParent")
                .and_then(|parent| parent.downcast::<AXUIElement>().ok());
        }
    }
    frames
}

unsafe fn frame(element: &AXUIElement) -> Option<Rect> {
    let (mut origin, mut size) = (CGPoint::ZERO, CGSize::ZERO);
    unsafe {
        let value = attribute(element, "AXPosition")?
            .downcast::<AXValue>()
            .ok()?;
        value
            .value(AXValueType::CGPoint, NonNull::from(&mut origin).cast())
            .then_some(())?;
        let value = attribute(element, "AXSize")?.downcast::<AXValue>().ok()?;
        value
            .value(AXValueType::CGSize, NonNull::from(&mut size).cast())
            .then_some(())?;
    }
    Some(Rect::new(
        origin.x as f32,
        origin.y as f32,
        size.width as f32,
        size.height as f32,
    ))
}

unsafe fn attribute(element: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut value: *const CFType = std::ptr::null();
    unsafe {
        element.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value));
        NonNull::new(value.cast_mut()).map(|value| CFRetained::from_raw(value))
    }
}

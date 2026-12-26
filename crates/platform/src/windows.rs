//! The windows on screen, front to back, for snapping a selection to them.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use snipeek_core::Rect;

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub id: u32,
    pub pid: i32,
    pub app: String,
    /// Empty when the window has no title or screen recording is not allowed.
    pub title: String,
    /// 0 for ordinary windows, higher for menus, the Dock and the menu bar.
    pub layer: i32,
    /// In points from the top left of the main display.
    pub frame: Rect,
}

type Info = NSDictionary<NSString, AnyObject>;

/// Lists the visible windows, the frontmost first.
pub fn on_screen() -> Vec<WindowInfo> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return Vec::new();
    };
    // SAFETY: CFArray and CFDictionary are toll-free bridged, and the list holds dictionaries
    // with string keys.
    let list = unsafe { &*(&raw const *list).cast::<NSArray<Info>>() };
    list.iter().filter_map(|info| read(&info)).collect()
}

fn read(info: &Info) -> Option<WindowInfo> {
    let bounds = value(info, "kCGWindowBounds")?;
    let bounds = bounds.downcast_ref::<NSDictionary>()?;
    // SAFETY: The bounds are a dictionary of strings to numbers.
    let bounds = unsafe { &*(&raw const *bounds).cast::<Info>() };
    let frame = Rect::new(
        number(bounds, "X")? as f32,
        number(bounds, "Y")? as f32,
        number(bounds, "Width")? as f32,
        number(bounds, "Height")? as f32,
    );
    if frame.is_empty() || number(info, "kCGWindowAlpha").is_some_and(|alpha| alpha <= 0.01) {
        return None;
    }
    Some(WindowInfo {
        id: number(info, "kCGWindowNumber")? as u32,
        pid: number(info, "kCGWindowOwnerPID")? as i32,
        app: string(info, "kCGWindowOwnerName"),
        title: string(info, "kCGWindowName"),
        layer: number(info, "kCGWindowLayer")? as i32,
        frame,
    })
}

fn value(info: &Info, key: &str) -> Option<Retained<AnyObject>> {
    info.objectForKey(&NSString::from_str(key))
}

fn number(info: &Info, key: &str) -> Option<f64> {
    Some(value(info, key)?.downcast_ref::<NSNumber>()?.doubleValue())
}

fn string(info: &Info, key: &str) -> String {
    value(info, key)
        .and_then(|value| {
            value
                .downcast_ref::<NSString>()
                .map(|text| text.to_string())
        })
        .unwrap_or_default()
}

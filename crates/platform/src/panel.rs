//! Settings of native windows that GPUI does not offer.

use anyhow::{Context, Result, bail};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSEvent, NSFloatingWindowLevel, NSPopUpMenuWindowLevel, NSScreen, NSScreenSaverWindowLevel,
    NSView, NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use snipeek_core::{Point, Rect};
use tray_icon::menu::ContextMenu;
use tray_icon::menu::dpi::LogicalPosition;

use crate::tray::Entry;

/// Makes a window cover `frame` exactly, over the menu bar, the Dock and full screen apps.
pub fn make_overlay(window: &impl HasWindowHandle, frame: Rect) -> Result<()> {
    let window = native(window)?;
    // Titled windows are pushed out from under the menu bar.
    window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
    window.setLevel(NSScreenSaverWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    window.setHasShadow(false);
    window.setMovable(false);
    set_frame(&window, frame)
}

/// Makes a window float over ordinary ones on every desktop, without a frame of its own.
pub fn make_floating(window: &impl HasWindowHandle, frame: Rect, shadow: bool) -> Result<()> {
    let window = native(window)?;
    window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
    window.setLevel(NSFloatingWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    window.setHasShadow(shadow);
    window.setHidesOnDeactivate(false);
    set_frame(&window, frame)
}

/// Puts an overlay under the windows in which input methods offer their words, and back.
pub fn lower_for_typing(window: &impl HasWindowHandle, typing: bool) -> Result<()> {
    let level = if typing {
        NSPopUpMenuWindowLevel - 1
    } else {
        NSScreenSaverWindowLevel
    };
    native(window)?.setLevel(level);
    Ok(())
}

pub fn move_to(window: &impl HasWindowHandle, frame: Rect) -> Result<()> {
    set_frame(&*native(window)?, frame)
}

/// Lets the mouse through to what is behind a window.
pub fn set_click_through(window: &impl HasWindowHandle, through: bool) -> Result<()> {
    native(window)?.setIgnoresMouseEvents(through);
    Ok(())
}

pub fn set_opacity(window: &impl HasWindowHandle, opacity: f32) -> Result<()> {
    native(window)?.setAlphaValue(f64::from(opacity));
    Ok(())
}

pub fn set_visible(window: &impl HasWindowHandle, visible: bool) -> Result<()> {
    let window = native(window)?;
    if visible {
        window.orderFrontRegardless()
    } else {
        window.orderOut(None)
    }
    Ok(())
}

pub fn make_key(window: &impl HasWindowHandle) -> Result<()> {
    native(window)?.makeKeyWindow();
    Ok(())
}

/// Shows a menu at the mouse, or at a place given from the top left of the window. What is chosen
/// goes to the receiver of the menu bar icon.
pub fn show_menu(
    window: &impl HasWindowHandle,
    entries: &[Entry],
    at: Option<Point>,
) -> Result<()> {
    let window = native(window)?;
    let view = window.contentView().context("the window is empty")?;
    let menu = crate::tray::menu(entries)?;
    let at = at.map(|at| LogicalPosition::new(at.x, at.y).into());
    // SAFETY: The view is alive while the menu is open, which is as long as this call.
    unsafe {
        menu.show_context_menu_for_nsview(Retained::as_ptr(&view).cast(), at);
    }
    Ok(())
}

/// Where the mouse is, in points from the top left of the main display.
pub fn mouse() -> Result<Point> {
    let at = NSEvent::mouseLocation();
    Ok(Point::new(at.x as f32, (main_height()? - at.y) as f32))
}

/// The displays with the parts of them that the menu bar and the Dock leave free.
pub fn displays() -> Result<Vec<(Rect, Rect)>> {
    let marker = MainThreadMarker::new().context("windows belong to the main thread")?;
    let height = main_height()?;
    let turn = |frame: NSRect| {
        Rect::new(
            frame.origin.x as f32,
            (height - frame.origin.y - frame.size.height) as f32,
            frame.size.width as f32,
            frame.size.height as f32,
        )
    };
    Ok(NSScreen::screens(marker)
        .iter()
        .map(|screen| (turn(screen.frame()), turn(screen.visibleFrame())))
        .collect())
}

/// Where a window is, in points from the top left of the main display.
pub fn frame(window: &impl HasWindowHandle) -> Result<Rect> {
    let frame = native(window)?.frame();
    Ok(Rect::new(
        frame.origin.x as f32,
        (main_height()? - frame.origin.y - frame.size.height) as f32,
        frame.size.width as f32,
        frame.size.height as f32,
    ))
}

/// The number the window server knows a window by.
pub fn window_id(window: &impl HasWindowHandle) -> Result<u32> {
    Ok(native(window)?.windowNumber() as u32)
}

pub fn is_key(window: &impl HasWindowHandle) -> Result<bool> {
    Ok(native(window)?.isKeyWindow())
}

fn set_frame(window: &NSWindow, frame: Rect) -> Result<()> {
    let (y, height) = (f64::from(frame.y), f64::from(frame.height));
    let origin = NSPoint::new(f64::from(frame.x), main_height()? - y - height);
    let size = NSSize::new(f64::from(frame.width), height);
    window.setFrame_display(NSRect::new(origin, size), true);
    Ok(())
}

/// AppKit measures from the bottom of the main display, everything else here from its top.
pub(crate) fn main_height() -> Result<f64> {
    let marker = MainThreadMarker::new().context("windows belong to the main thread")?;
    let screens = NSScreen::screens(marker);
    Ok(screens
        .firstObject()
        .context("there is no display")?
        .frame()
        .size
        .height)
}

fn native(window: &impl HasWindowHandle) -> Result<Retained<NSWindow>> {
    MainThreadMarker::new().context("windows belong to the main thread")?;
    let handle = window
        .window_handle()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        bail!("not an AppKit window");
    };
    // SAFETY: The handle borrows a live view, and this is the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window().context("the view is in no window")
}

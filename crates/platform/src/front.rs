//! The app that has the keyboard.

use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};

/// The process of the app in front, unless that is this one.
pub fn other_app() -> Option<i32> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let process = app.processIdentifier();
    (process != std::process::id() as i32).then_some(process)
}

/// Gives the keyboard back to an app. One that has quit in the meantime is left out.
pub fn bring_back(process: i32) {
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(process) {
        app.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

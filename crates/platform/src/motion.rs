//! Whether things on the screen should move as little as possible.

use objc2_app_kit::NSWorkspace;

/// "Reduce motion" in the system settings.
pub fn is_reduced() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

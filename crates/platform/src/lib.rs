//! What Snipeek asks of macOS: pixels, windows, keys and permissions.
#![cfg(target_os = "macos")]

pub mod capture;
pub mod codes;
pub mod color;
pub mod elements;
pub mod front;
pub mod glow;
pub mod heic;
pub mod hotkeys;
pub mod input;
pub mod login;
pub mod motion;
pub mod ocr;
pub mod panel;
pub mod pasteboard;
pub mod record;
pub mod system_keys;
pub mod touch;
pub mod translate;
pub mod tray;
pub mod update;
pub mod video;
pub mod windows;

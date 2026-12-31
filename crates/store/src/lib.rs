//! What Snipeek keeps on this Mac: the captures and the settings.

mod history;
mod settings;

use std::path::PathBuf;

pub use history::{History, NewShot, Shot};
pub use settings::{
    Command, FILE_NAME, FileType, Language, SYSTEM_KEYS, Settings, ThemeChoice, default_shortcuts,
};

/// Where everything is kept. `SNIPEEK_HOME` moves it, as tests and trial runs do.
pub fn home() -> PathBuf {
    match std::env::var_os("SNIPEEK_HOME") {
        Some(path) => PathBuf::from(path),
        None => dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Snipeek"),
    }
}

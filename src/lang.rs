//! The language of the interface.

use std::sync::atomic::{AtomicBool, Ordering};

use snipeek_store::Language;

static CHINESE: AtomicBool = AtomicBool::new(true);

pub fn set(language: Language) {
    let chinese = match language {
        Language::Chinese => true,
        Language::English => false,
        Language::System => sys_locale::get_locale().is_some_and(|tag| tag.starts_with("zh")),
    };
    CHINESE.store(chinese, Ordering::Relaxed);
}

pub fn is_chinese() -> bool {
    CHINESE.load(Ordering::Relaxed)
}

/// The permission to control other apps, by the name System Settings gives it.
pub fn control_permission() -> &'static str {
    if snipeek_platform::elements::is_called_override() {
        tr("系统与App保护覆盖", "System & App Protection Override")
    } else {
        tr("辅助功能", "Accessibility")
    }
}

/// Picks the text for the current language.
pub fn tr<T>(chinese: T, english: T) -> T {
    if is_chinese() { chinese } else { english }
}

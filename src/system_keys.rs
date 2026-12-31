//! The keys macOS has for its own screenshots, which can open Snipeek instead.

use std::time::Duration;

use anyhow::Result;
use gpui::App;
use snipeek_platform::capture;
use snipeek_platform::hotkeys::Conflict;
use snipeek_platform::system_keys::{self as system, Taken};
use snipeek_store::SYSTEM_KEYS;

use crate::app::{self, Snipeek};
use crate::lang::tr;
use crate::{notice, output, update};

/// How long after the start they are offered, when other notices are gone.
const FIRST: Duration = Duration::from_secs(5);

/// What of the system's belongs to Snipeek now.
#[derive(Default)]
pub struct SystemKeys {
    taken: Option<Taken>,
    /// Those that someone else has, even so.
    pub conflicts: Vec<(&'static str, Conflict)>,
}

fn all() -> [&'static str; 3] {
    SYSTEM_KEYS.map(|(_, keys)| keys)
}

/// Whether there is a way to take them on this Mac.
pub fn can_be_taken() -> bool {
    system::can_be_taken()
}

/// Takes the keys from the system or gives them back, as the settings say.
pub fn settle(snipeek: &mut Snipeek) -> Result<()> {
    if !snipeek.settings.system_keys {
        snipeek.system_keys.taken = None;
    } else if snipeek.system_keys.taken.is_none() || system::are_on(&all()) {
        // The old ones are given back first, not after the new ones were taken.
        snipeek.system_keys.taken = None;
        snipeek.system_keys.taken = Some(Taken::new(&all())?);
    }
    Ok(())
}

/// Whether the system has turned them on again, as it does when its own settings change.
pub fn are_lost(snipeek: &Snipeek) -> bool {
    snipeek.system_keys.taken.is_some() && system::are_on(&all())
}

/// Turns this on or off for good.
pub fn set(on: bool, cx: &mut App) {
    Snipeek::update_settings(cx, |settings| {
        settings.system_keys = on;
        settings.offered_system_keys = true;
    });
    if let Err(error) = Snipeek::update(cx, settle) {
        Snipeek::update_settings(cx, |settings| settings.system_keys = false);
        let what = tr(
            "未能接管系统截图键",
            "Couldn’t take over the screenshot keys",
        );
        output::failed(what, &error, cx);
    }
    app::register_shortcuts(cx);
    app::refresh_menu(cx);
    cx.refresh_windows();
}

/// Takes them at the start if that was chosen, and sees that the system gets them back at the end.
pub fn start(cx: &mut App) {
    if let Err(error) = Snipeek::update(cx, settle) {
        eprintln!("the system keeps its screenshot keys: {error:#}");
    }
    cx.on_app_quit(|cx| {
        Snipeek::update(cx, |snipeek| snipeek.system_keys.taken = None);
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(FIRST).await;
            if !cx.update(|cx| update::is_in_use(cx)) {
                break;
            }
        }
        cx.update(offer);
    })
    .detach();
}

/// Offers them once to those who could want them.
fn offer(cx: &mut App) {
    let settings = &Snipeek::get(cx).settings;
    let is_known = settings.system_keys || settings.offered_system_keys;
    if is_known || !capture::has_permission() || !can_be_taken() || !system::are_on(&all()) {
        return;
    }
    Snipeek::update_settings(cx, |settings| settings.offered_system_keys = true);
    let accept = |cx: &mut App| {
        set(true, cx);
        if Snipeek::get(cx).settings.system_keys {
            let text = tr(
                "已开启，可在「设置 > 快捷键」中关闭",
                "Turned on. You can change it in Settings > Shortcuts.",
            );
            notice::show(text, cx);
        }
    };
    notice::ask(
        tr(
            "用系统的截图键 ⇧⌘4 打开 Snipeek？",
            "Use macOS’s screenshot keys for Snipeek?",
        ),
        tr("开启", "Turn on"),
        accept,
        cx,
    );
}

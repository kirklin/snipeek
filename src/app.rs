//! The running app: what is open, and what its shortcuts and menus do.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use gpui::{
    ActivationPolicy, AnyWindowHandle, App, AppContext, BorrowAppContext, Global, WindowHandle,
};
use snipeek_core::ocr::TextLine;
use snipeek_core::{Bitmap, Rect};
use snipeek_platform::capture::DisplayShot;
use snipeek_platform::hotkeys::{Conflict, Hotkeys};
use snipeek_platform::tray::{Entry, Tray};
use snipeek_platform::{capture, codes, motion, ocr, windows};
use snipeek_store::{Command, History, Settings};

use crate::countdown::{self, Countdown};
use crate::gallery::{self, Gallery};
use crate::lang::{self, tr};
use crate::output::Product;
use crate::overlay::{self, Mode, Overlay};
use crate::pin::{self, Pin};
use crate::preferences::{self, Page, Preferences};
use crate::recorder::Recorder;
use crate::system_keys::{self, SystemKeys};
use crate::theme::Theme;
use crate::thumbnail::{self, Thumbnail};
use crate::update::{self, Ready, Updates};
use crate::{logo, notice, output, shortcut, touch};

pub struct Snipeek {
    pub home: PathBuf,
    pub settings: Settings,
    pub history: Arc<Mutex<History>>,
    pub overlays: Vec<WindowHandle<Overlay>>,
    pub pins: Vec<(u64, WindowHandle<Pin>)>,
    pub next_pin: u64,
    pub notice: Option<AnyWindowHandle>,
    pub thumbnail: Option<WindowHandle<Thumbnail>>,
    pub countdown: Option<Countdown>,
    pub hotkeys: Hotkeys<Command>,
    /// The commands whose keys someone else uses, too.
    pub conflicts: HashMap<Command, Conflict>,
    pub system_keys: SystemKeys,
    /// Whether the shortcuts are off because new keys are being chosen.
    pub choosing_keys: bool,
    pub recorder: Option<WindowHandle<Recorder>>,
    pub gallery: Option<WindowHandle<Gallery>>,
    pub preferences: Option<WindowHandle<Preferences>>,
    pub updates: Updates,
    tray: Tray,
    pins_hidden: bool,
    capturing: bool,
}

impl Global for Snipeek {}

impl Snipeek {
    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn update<R>(cx: &mut App, change: impl FnOnce(&mut Self) -> R) -> R {
        cx.update_global(|snipeek: &mut Self, _| change(snipeek))
    }

    pub fn update_settings(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let saved = Self::update(cx, |snipeek| {
            change(&mut snipeek.settings);
            snipeek.settings.save(&snipeek.home)
        });
        if let Err(error) = saved {
            output::failed(tr("未能保存设置", "Couldn’t save settings"), &error, cx);
        }
    }
}

pub fn start(cx: &mut App) -> Result<()> {
    cx.set_activation_policy(ActivationPolicy::Accessory);
    cx.text_system()
        .add_fonts(vec![lucide_icons::LUCIDE_FONT_BYTES.into()])?;
    let home = snipeek_store::home();
    std::fs::create_dir_all(&home)?;
    let settings = Settings::load(&home);
    lang::set(settings.language);
    Theme::apply(settings.theme, cx);
    let history = Arc::new(Mutex::new(History::open(&home)?));
    let (hotkeys, pressed) = Hotkeys::new()?;
    let (tray, chosen) = Tray::new(
        &logo::mask(36),
        36,
        &menu(&settings, &HashMap::new(), &[], false, false, None),
    )?;
    let keep_days = settings.keep_days;
    cx.set_global(Snipeek {
        home,
        settings,
        history: history.clone(),
        overlays: Vec::new(),
        pins: Vec::new(),
        next_pin: 0,
        notice: None,
        thumbnail: None,
        countdown: None,
        hotkeys,
        conflicts: HashMap::new(),
        system_keys: SystemKeys::default(),
        choosing_keys: false,
        recorder: None,
        gallery: None,
        preferences: None,
        updates: Updates::new(),
        tray,
        pins_hidden: false,
        capturing: false,
    });
    system_keys::start(cx);
    register_shortcuts(cx);
    refresh_menu(cx);
    let snipeek = Snipeek::get(cx);
    let used = snipeek.settings.shortcuts.iter();
    let own = used.filter(|(command, _)| snipeek.conflicts.contains_key(command));
    let of_the_system = snipeek.system_keys.conflicts.iter();
    let keys: Vec<String> = own
        .map(|(_, keys)| shortcut::label(keys))
        .chain(of_the_system.map(|(keys, _)| shortcut::label(keys)))
        .collect();
    if !keys.is_empty() {
        let keys = keys.join(tr("、", ", "));
        notice::show(
            tr(
                format!("快捷键 {keys} 已被占用，请在「设置 > 快捷键」中更改。"),
                format!("{keys} is already in use. Change it in Settings > Shortcuts."),
            ),
            cx,
        );
    }
    cx.set_reduce_motion(motion::is_reduced());
    watch(cx);
    update::start(cx);
    cx.spawn(async move |cx| {
        while let Ok(id) = pressed.recv().await {
            cx.update(|cx| {
                if let Some(command) = Snipeek::get(cx).hotkeys.command(id) {
                    run(command, cx);
                }
            });
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Ok(id) = chosen.recv().await {
            cx.update(|cx| choose(&id, cx));
        }
    })
    .detach();
    pin::restore(cx);
    if !capture::has_permission() {
        preferences::open(Page::Access, cx);
    }
    // The first use of fonts and of text recognition is slow, so it happens now.
    cx.background_spawn(async move {
        snipeek_core::text::warm_up();
        thumbnail::clean_up();
        catch_up(&history, keep_days);
    })
    .detach();
    Ok(())
}

/// Deletes captures that are too old and reads the text of those that were left out.
fn catch_up(history: &Mutex<History>, keep_days: u32) {
    let work = || -> Result<()> {
        if keep_days > 0 {
            let oldest = chrono::Utc::now().timestamp() - i64::from(keep_days) * 86_400;
            history.lock().unwrap().delete_before(oldest)?;
        }
        codes::prepare()?;
        ocr::prepare()?;
        read_left_out(history, ocr::recognize)
    };
    if let Err(error) = work() {
        eprintln!("the history is not complete: {error:#}");
    }
}

/// Reads the text of captures that have none yet. One that cannot be read does not keep the others
/// from it.
fn read_left_out(
    history: &Mutex<History>,
    recognize: impl Fn(&Bitmap) -> Result<Vec<TextLine>>,
) -> Result<()> {
    let read = |id| -> Result<()> {
        let image = {
            let history = history.lock().unwrap();
            let Some(shot) = history.get(id)? else {
                return Ok(());
            };
            history.image(&shot)?
        };
        let lines = recognize(&image)?;
        history.lock().unwrap().set_lines(id, &lines)
    };
    let unread = history.lock().unwrap().unread()?;
    for id in unread {
        if let Err(error) = read(id) {
            eprintln!("the text of capture {id} cannot be read: {error:#}");
        }
    }
    Ok(())
}

/// Registers all shortcuts anew and notes which of them someone else uses.
pub fn register_shortcuts(cx: &mut App) {
    Snipeek::update(cx, |snipeek| {
        snipeek.choosing_keys = false;
        snipeek.conflicts.clear();
        snipeek.system_keys.conflicts.clear();
        for command in Command::ALL {
            snipeek.hotkeys.clear(&command);
        }
        for (command, keys) in &snipeek.settings.shortcuts {
            if let Some(conflict) = snipeek.hotkeys.conflict(keys) {
                snipeek.conflicts.insert(*command, conflict);
            }
            // Keys of the system can be registered, and work once they are turned off there.
            let _ = snipeek.hotkeys.add(*command, keys);
        }
        for (command, keys) in snipeek.settings.taken_keys() {
            if let Some(conflict) = snipeek.hotkeys.conflict(keys) {
                snipeek.system_keys.conflicts.push((keys, conflict));
            }
            let _ = snipeek.hotkeys.add(command, keys);
        }
    });
}

/// Takes the keys another app had as soon as it is closed, holds those of the system, and follows
/// what that says about motion.
fn watch(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            cx.update(|cx| {
                cx.set_reduce_motion(motion::is_reduced());
                let snipeek = Snipeek::get(cx);
                let changed = |keys: &str, conflict: &Conflict| {
                    snipeek.hotkeys.conflict(keys) != Some(*conflict)
                };
                let is_free = |(command, conflict): (&Command, &Conflict)| {
                    let keys = snipeek.settings.shortcuts.get(command);
                    keys.is_some_and(|keys| changed(keys, conflict))
                };
                let are_lost = system_keys::are_lost(snipeek);
                let mut of_the_system = snipeek.system_keys.conflicts.iter();
                let any_free = snipeek.conflicts.iter().any(is_free)
                    || of_the_system.any(|(keys, conflict)| changed(keys, conflict));
                if !snipeek.choosing_keys && (are_lost || any_free) {
                    if let Err(error) = Snipeek::update(cx, system_keys::settle) {
                        eprintln!("the system has its screenshot keys again: {error:#}");
                    }
                    register_shortcuts(cx);
                    refresh_menu(cx);
                    cx.refresh_windows();
                }
            });
        }
    })
    .detach();
}

pub fn title(command: Command) -> &'static str {
    match command {
        Command::Capture => tr("截图", "Capture"),
        Command::Screen => tr("全屏截图", "Capture whole screen"),
        Command::DelayedCapture => tr("延时截图", "Delayed capture"),
        Command::Pin => tr("贴图", "Pin clipboard"),
        Command::Text => tr("识别文字", "Recognize text"),
        Command::Translate => tr("翻译屏幕", "Translate screen"),
        Command::Measure => tr("测量", "Measure"),
        Command::LongCapture => tr("长截图", "Long capture"),
        Command::Record => tr("录屏", "Record screen"),
        Command::TogglePins => tr("显示或隐藏贴图", "Show or hide pins"),
        Command::ReleasePins => tr("关闭鼠标穿透", "Turn off click through"),
        Command::History => tr("历史记录", "History"),
        Command::Settings => tr("设置...", "Settings..."),
    }
}

fn menu(
    settings: &Settings,
    conflicts: &HashMap<Command, Conflict>,
    lost: &[(&str, Conflict)],
    any_through: bool,
    recording: bool,
    update: Option<&Ready>,
) -> Vec<Entry> {
    let item = |command: Command| Entry::Item {
        id: command.id().into(),
        title: match command {
            Command::Record if recording => tr("停止录屏", "Stop recording").into(),
            Command::DelayedCapture => {
                let (title, delay) = (title(command), settings.delay);
                tr(
                    format!("{title}（{delay}秒）"),
                    format!("{title} ({delay} s)"),
                )
            }
            _ => title(command).to_owned(),
        },
        // Keys that do something else are not shown.
        keys: settings
            .shortcuts
            .get(&command)
            .filter(|_| !conflicts.contains_key(&command))
            .cloned()
            .or_else(|| {
                let mut taken = settings.taken_keys();
                let is_lost = |keys: &str| lost.iter().any(|(other, _)| *other == keys);
                let (_, keys) = taken.find(|(other, keys)| *other == command && !is_lost(keys))?;
                Some(keys.into())
            }),
    };
    let mut entries = vec![
        item(Command::Capture),
        item(Command::Screen),
        item(Command::DelayedCapture),
        item(Command::Text),
        item(Command::Translate),
        item(Command::Measure),
        item(Command::LongCapture),
        item(Command::Record),
        Entry::Line,
        item(Command::Pin),
        item(Command::TogglePins),
    ];
    if any_through {
        entries.push(item(Command::ReleasePins));
    }
    entries.extend([
        Entry::Line,
        item(Command::History),
        item(Command::Settings),
        Entry::Line,
    ]);
    entries.extend(update.map(|Ready { version, .. }| Entry::Item {
        id: "update".into(),
        title: tr(format!("更新到 {version}"), format!("Update to {version}")),
        keys: None,
    }));
    entries.extend([
        Entry::Item {
            id: "about".into(),
            title: tr("关于 Snipeek", "About Snipeek").into(),
            keys: None,
        },
        Entry::Item {
            id: "quit".into(),
            title: tr("退出 Snipeek", "Quit Snipeek").into(),
            keys: None,
        },
    ]);
    entries
}

pub fn refresh_menu(cx: &mut App) {
    let any_through = Snipeek::get(cx)
        .pins
        .iter()
        .any(|(_, pin)| pin.read(cx).is_ok_and(Pin::is_click_through));
    let snipeek = Snipeek::get(cx);
    let recording = snipeek
        .recorder
        .is_some_and(|window| window.read(cx).is_ok_and(Recorder::is_recording));
    if let Err(error) = snipeek.tray.set_menu(&menu(
        &snipeek.settings,
        &snipeek.conflicts,
        &snipeek.system_keys.conflicts,
        any_through,
        recording,
        snipeek.updates.ready.as_ref(),
    )) {
        eprintln!("the menu is out of date: {error:#}");
    }
}

/// Text beside the icon in the menu bar.
pub fn set_status(text: Option<&str>, cx: &App) {
    Snipeek::get(cx).tray.set_title(text);
}

fn choose(id: &str, cx: &mut App) {
    if id == "quit" {
        cx.quit();
    } else if id == "about" {
        preferences::open(Page::About, cx);
    } else if id == "update" {
        update::update_now(cx);
    } else if let Some(command) = Command::from_id(id) {
        run(command, cx);
    } else if let Some(what) = id.strip_prefix("history:") {
        if let Some(window) = Snipeek::get(cx).gallery {
            let _ = window.update(cx, |gallery, window, cx| gallery.act(what, window, cx));
        }
    } else if let Some((pin, what)) = id
        .strip_prefix("pin:")
        .and_then(|rest| rest.split_once(':'))
    {
        let window = Snipeek::get(cx)
            .pins
            .iter()
            .find(|(other, _)| pin.parse() == Ok(*other))
            .map(|(_, window)| *window);
        if let Some(window) = window {
            let _ = window.update(cx, |pin, window, cx| pin.act(what, window, cx));
            refresh_menu(cx);
        }
    }
}

pub fn run(command: Command, cx: &mut App) {
    match command {
        Command::Capture => capture(Mode::Capture, None, cx),
        Command::Screen => capture_screen(cx),
        Command::DelayedCapture => capture_later(None, cx),
        Command::Text => capture(Mode::Text, None, cx),
        Command::Translate => capture(Mode::Translate, None, cx),
        Command::Measure => capture(Mode::Measure, None, cx),
        Command::LongCapture => capture(Mode::LongCapture, None, cx),
        Command::Record => match Snipeek::get(cx).recorder {
            Some(window) => {
                let _ = window.update(cx, |recorder, window, cx| recorder.toggle(window, cx));
            }
            None => capture(Mode::Record, None, cx),
        },
        Command::Pin => {
            // During a capture the same key pins the selection.
            let overlay = Snipeek::get(cx).overlays.iter().copied().find(|window| {
                let ready = |overlay: &Overlay| overlay.has_selection();
                window.read(cx).is_ok_and(ready)
            });
            match overlay {
                Some(window) => {
                    let _ = window.update(cx, |overlay, window, cx| overlay.pin(window, cx));
                }
                None if Snipeek::get(cx).overlays.is_empty() => pin::from_clipboard(cx),
                None => {}
            }
        }
        Command::TogglePins => {
            let hidden = Snipeek::update(cx, |snipeek| {
                snipeek.pins_hidden = !snipeek.pins_hidden && !snipeek.pins.is_empty();
                snipeek.pins_hidden
            });
            for (_, window) in Snipeek::get(cx).pins.clone() {
                let _ = window.update(cx, |_, window, _| {
                    snipeek_platform::panel::set_visible(window, !hidden)
                });
            }
        }
        Command::ReleasePins => {
            for (_, window) in Snipeek::get(cx).pins.clone() {
                let _ = window.update(cx, |pin, window, cx| {
                    if pin.is_click_through() {
                        pin.set_click_through(false, window, cx);
                    }
                });
            }
            refresh_menu(cx);
        }
        Command::History => gallery::open(cx),
        Command::Settings => preferences::open(Page::General, cx),
    }
}

/// Captures after a while, so that menus and the like can be opened. The same command calls it
/// off. The area is chosen again when there is one.
pub fn capture_later(area: Option<(u32, Rect)>, cx: &mut App) {
    if countdown::cancel(cx) || !Snipeek::get(cx).overlays.is_empty() {
        return;
    }
    let delay = Snipeek::get(cx).settings.delay;
    countdown::start(delay, move |cx| capture(Mode::Capture, area, cx), cx);
}

/// Makes ready for a capture, unless one is on its way.
fn begin(cx: &mut App) -> bool {
    let busy = Snipeek::update(cx, |snipeek| {
        let busy = snipeek.capturing || !snipeek.overlays.is_empty();
        // What is open already does not reset this.
        snipeek.capturing |= !busy;
        busy
    });
    if !busy {
        // The small picture of the last capture would be in this one.
        thumbnail::close(cx);
    }
    !busy
}

fn capture_options(cx: &App) -> capture::Options {
    let settings = &Snipeek::get(cx).settings;
    capture::Options {
        pointer: settings.show_pointer,
        hdr: settings.hdr,
    }
}

/// Copies the whole display with the mouse at once.
fn capture_screen(cx: &mut App) {
    if !capture::has_permission() {
        preferences::open(Page::Access, cx);
        return;
    }
    if !begin(cx) {
        return;
    }
    let (at, options) = (touch::pointer(), capture_options(cx));
    cx.spawn(async move |cx| {
        let taken = cx
            .background_spawn(async move {
                let DisplayShot { image, .. } = capture::display_at(at, options)?;
                let whole = Rect::new(0., 0., image.width as f32, image.height as f32);
                Product::cut(&image, whole, &[])
            })
            .await;
        cx.update(|cx| {
            Snipeek::update(cx, |snipeek| snipeek.capturing = false);
            match taken {
                Ok(product) => output::copy(product, cx),
                Err(error) => {
                    output::failed(tr("未能截图", "Couldn’t capture the screen"), &error, cx)
                }
            }
        });
    })
    .detach();
}

/// Freezes the screen and lets the user pick a part of it, which begins as `area` of a display.
fn capture(mode: Mode, area: Option<(u32, Rect)>, cx: &mut App) {
    if !capture::has_permission() {
        preferences::open(Page::Access, cx);
        return;
    }
    // The same keys that start measuring or translating end it.
    let overlays = &Snipeek::get(cx).overlays;
    let ends = overlays
        .iter()
        .any(|window| window.read(cx).is_ok_and(|overlay| overlay.ends_with(mode)));
    if ends {
        overlay::close_all(cx);
        return;
    }
    if !begin(cx) {
        return;
    }
    let mut options = capture_options(cx);
    options.pointer &= mode == Mode::Capture;
    // Long captures and recordings take pictures of their own.
    options.hdr &= !matches!(mode, Mode::Measure | Mode::LongCapture | Mode::Record);
    cx.spawn(async move |cx| {
        let taken = cx
            .background_spawn(async move {
                let list = windows::on_screen();
                capture::displays(options).map(|shots| (shots, list))
            })
            .await;
        cx.update(|cx| {
            Snipeek::update(cx, |snipeek| snipeek.capturing = false);
            match taken {
                Ok((shots, list)) => {
                    overlay::open(mode, shots, list, cx);
                    if let Some((display, area)) = area {
                        overlay::select(display, area, cx);
                    }
                }
                Err(error) => {
                    output::failed(tr("未能截图", "Couldn’t capture the screen"), &error, cx)
                }
            }
        });
    })
    .detach();
}

/// Only the display with the mouse shows the loupe.
pub fn others_lost_mouse(display: u32, cx: &mut App) {
    let overlays = Snipeek::get(cx).overlays.clone();
    cx.defer(move |cx| {
        for window in overlays {
            let _ = window.update(cx, |overlay, _, cx| {
                if overlay.display_id() != display {
                    overlay.lose_mouse(cx);
                }
            });
        }
    });
}

pub fn close_pins(cx: &mut App) {
    for (_, window) in Snipeek::get(cx).pins.clone() {
        let _ = window.update(cx, |pin, window, cx| pin.close(window, cx));
    }
}

/// Called when captures were added or deleted.
pub fn history_changed(cx: &mut App) {
    if let Some(window) = Snipeek::get(cx).gallery {
        let _ = window.update(cx, |gallery, window, cx| gallery.reload(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use snipeek_store::NewShot;

    use super::*;

    #[test]
    fn a_lost_picture_does_not_keep_older_captures_from_being_read() {
        let home = std::env::temp_dir().join(format!("snipeek-app-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let mut history = History::open(&home).unwrap();
        let image = Bitmap::new(2, 2, 1., vec![255; 16]).unwrap();
        let [old, lost, new] = [1, 2, 3].map(|created_at| {
            let shot = NewShot {
                image: &image,
                marks: &[],
                app: "",
                title: "",
                screen: None,
                created_at,
            };
            history.add(&shot).unwrap()
        });
        std::fs::remove_file(history.image_path(lost)).unwrap();
        let history = Mutex::new(history);
        read_left_out(&history, |_| Ok(Vec::new())).unwrap();
        let history = history.into_inner().unwrap();
        assert_eq!(history.unread().unwrap(), [lost]);
        for id in [old, new] {
            assert!(history.get(id).unwrap().unwrap().lines.is_some());
        }
        let _ = std::fs::remove_dir_all(&home);
    }
}

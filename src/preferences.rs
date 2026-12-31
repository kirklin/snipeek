//! The settings window.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Anchor, AnchoredPositionMode, AnimationExt, AnyElement, App, AppContext, Bounds, ClickEvent,
    Context, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, PathPromptOptions, PromptLevel, Render, SharedString, Stateful,
    Styled, Subscription, Task, Window, WindowBounds, WindowOptions, anchored, canvas, deferred,
    div, point, prelude::*, px, relative, size,
};
use snipeek_core::color::ColorFormat;
use snipeek_platform::hotkeys::{self, Conflict};
use snipeek_platform::{capture, elements, login};
use snipeek_store::{
    Command, FILE_NAME, FileType, Language, SYSTEM_KEYS, Settings, ThemeChoice, default_shortcuts,
};

use crate::app::{self, Snipeek};
use crate::lang::{self, control_permission, tr};
use crate::output::About;
use crate::overlay::format_name;
use crate::surface::Surface;
use crate::text_input::{TextEvent, TextInput};
use crate::theme::{RADIUS, Theme};
use crate::ui::{self, IconButton, IconName, TOP, Weight, icon, segments};
use crate::update::{self, State};
use crate::{logo, motion, output, recorder, shortcut, system_keys, toolbar, touch};

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    General,
    Shortcuts,
    Capture,
    Record,
    Access,
    About,
}

impl Page {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Capture,
        Self::Record,
        Self::Shortcuts,
        Self::Access,
        Self::About,
    ];

    fn name(self) -> (&'static str, IconName) {
        match self {
            Self::General => (tr("通用", "General"), IconName::Settings),
            Self::Capture => (tr("截图", "Capture"), IconName::Crop),
            Self::Record => (tr("录屏", "Recording"), IconName::Video),
            Self::Shortcuts => (tr("快捷键", "Shortcuts"), IconName::Keyboard),
            Self::Access => (tr("权限", "Permissions"), IconName::ShieldCheck),
            Self::About => (tr("关于", "About"), IconName::Info),
        }
    }
}

const SIDE: f32 = 196.;
/// The space on both sides of the settings.
const EDGE: f32 = 32.;
/// The first page of the second group in the list of pages.
const SECOND: usize = 4;

/// What a backdrop can be colored with.
const BACKDROPS: [[u8; 4]; 5] = [
    [244, 244, 245, 255],
    [255, 255, 255, 255],
    [212, 212, 216, 255],
    [63, 63, 70, 255],
    [24, 24, 27, 255],
];

type Choose = Rc<dyn Fn(&mut Preferences, usize, &mut Window, &mut Context<Preferences>)>;

/// The choices of a setting while they are shown.
struct Menu {
    id: &'static str,
    count: usize,
    /// The choice that the mouse or the arrow keys are at.
    lit: usize,
    choose: Choose,
}

pub struct Preferences {
    focus: FocusHandle,
    page: Page,
    menu: Option<Menu>,
    /// The command whose new keys are awaited.
    listening: Option<Command>,
    /// Why the last keys were not taken.
    refused: Option<(Command, String)>,
    /// The keys that were seen going down, and since when, until it is clear who got them.
    seen: Option<(String, Instant)>,
    /// When keys last arrived here.
    heard: Option<Instant>,
    /// How many captures there are and how many bytes they take.
    usage: Option<(usize, u64)>,
    /// The app icon on a tile of some gray.
    icon: Option<(u8, Surface)>,
    /// How files are named.
    file_name: Entity<TextInput>,
    _naming: Subscription,
    /// Access can be given or taken away while the window is open.
    _watching: Task<()>,
}

pub fn open(page: Page, cx: &mut App) {
    show(page, cx);
    cx.activate(true);
}

/// Shows the window without taking the keyboard from another app.
pub fn show(page: Page, cx: &mut App) {
    if let Some(window) = Snipeek::get(cx).preferences {
        let shown = window.update(cx, |this, window, cx| {
            this.show(page, cx);
            window.activate_window();
        });
        if shown.is_ok() {
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(780.), px(600.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        is_resizable: false,
        titlebar: Some(ui::own_title_bar(tr("设置", "Settings"))),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    let window = cx.open_window(options, |window, cx| {
        touch::listen(window, cx);
        let own = Snipeek::get(cx).settings.file_name.clone();
        let file_name = cx.new(|cx| TextInput::new(own, cx).placeholder(FILE_NAME));
        let view = cx.new(|cx| Preferences {
            focus: cx.focus_handle(),
            _naming: cx.subscribe_in(&file_name, window, Preferences::name_files),
            file_name,
            page,
            menu: None,
            listening: None,
            refused: None,
            seen: None,
            heard: None,
            usage: None,
            icon: None,
            _watching: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }),
        });
        // Closing the window while it waits for keys must not leave the shortcuts off.
        cx.observe_release(&view, |this, cx| {
            if this.listening.is_some() {
                app::register_shortcuts(cx);
                app::refresh_menu(cx);
            }
        })
        .detach();
        view.update(cx, |this, cx| this.show(page, cx));
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    match window {
        Ok(window) => Snipeek::update(cx, |snipeek| snipeek.preferences = Some(window)),
        Err(error) => output::failed(tr("未能打开设置", "Couldn’t open settings"), &error, cx),
    }
}

impl Focusable for Preferences {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Preferences {
    fn change(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        Snipeek::update_settings(cx, change);
        cx.notify();
    }

    fn name_files(
        &mut self,
        input: &Entity<TextInput>,
        event: &TextEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextEvent::Changed => {
                let text = input.read(cx).text().trim();
                let name = if text.is_empty() { FILE_NAME } else { text }.to_owned();
                self.change(|settings| settings.file_name = name, cx);
            }
            TextEvent::Submitted | TextEvent::Cancelled => window.focus(&self.focus, cx),
        }
    }

    fn listen(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.refused = None;
        self.listening = Some(command);
        // Keys that are registered never arrive here.
        Snipeek::update(cx, |snipeek| {
            snipeek.choosing_keys = true;
            Command::ALL
                .iter()
                .for_each(|command| snipeek.hotkeys.clear(command))
        });
        window.focus(&self.focus, cx);
        (self.seen, self.heard) = (None, None);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
                let waiting = this.update_in(cx, |this, window, cx| {
                    this.look_for_missed_keys(command, window, cx)
                });
                if !waiting.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Keys that another app or the system has never arrive here. Without a word about it, they
    /// would seem to do nothing. Returns whether new keys are still awaited.
    fn look_for_missed_keys(
        &mut self,
        command: Command,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.listening != Some(command) {
            return false;
        }
        match (&self.seen, hotkeys::held()) {
            (None, Some(keys)) if window.is_window_active() => {
                self.seen = Some((keys, Instant::now()));
            }
            (Some((keys, since)), held) if since.elapsed() > Duration::from_millis(250) => {
                let arrived = self
                    .heard
                    .is_some_and(|heard| heard + Duration::from_millis(100) > *since);
                let can_be_used = keys.contains('+') || keys.starts_with('F');
                if !arrived && can_be_used && self.refused.is_none() {
                    let conflict = Snipeek::get(cx).hotkeys.conflict(keys);
                    let text = refusal(keys, conflict.unwrap_or(Conflict::OtherApp), cx);
                    self.refused = Some((command, text));
                    cx.notify();
                }
                if held.is_none() {
                    self.seen = None;
                }
            }
            _ => {}
        }
        true
    }

    fn stop_listening(&mut self, cx: &mut Context<Self>) {
        self.listening = None;
        app::register_shortcuts(cx);
        app::refresh_menu(cx);
        cx.notify();
    }

    fn set_keys(&mut self, command: Command, keys: Option<String>, cx: &mut Context<Self>) {
        self.refused = None;
        self.change(
            |settings| match keys {
                Some(keys) => drop(settings.shortcuts.insert(command, keys)),
                None => drop(settings.shortcuts.remove(&command)),
            },
            cx,
        );
        self.stop_listening(cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if let Some(menu) = &mut self.menu {
            cx.stop_propagation();
            match key.key.as_str() {
                "up" => menu.lit = menu.lit.saturating_sub(1),
                "down" => menu.lit = (menu.lit + 1).min(menu.count - 1),
                "enter" | "space" => {
                    let (choose, lit) = (menu.choose.clone(), menu.lit);
                    choose(self, lit, window, cx);
                }
                "escape" => self.menu = None,
                _ => {}
            }
            return cx.notify();
        }
        let Some(command) = self.listening else {
            if key.key == "escape" || (key.key == "w" && key.modifiers.platform) {
                window.remove_window();
            }
            return;
        };
        cx.stop_propagation();
        self.heard = Some(Instant::now());
        self.refused = None;
        if key.key == "escape" && !key.modifiers.modified() {
            return self.stop_listening(cx);
        }
        let keys = match shortcut::from_keystroke(key) {
            Ok(keys) => keys,
            Err(shortcut::Refusal::Unknown) => return,
            Err(shortcut::Refusal::Bare) => {
                let text = tr("请同时按下 ⌘、⌃ 或 ⌥", "Add ⌘, ⌃ or ⌥").to_owned();
                self.refused = Some((command, text));
                return cx.notify();
            }
        };
        let other = Snipeek::get(cx).settings.command_of(&keys);
        if let Some(other) = other.filter(|other| *other != command) {
            let name = app::title(other).trim_end_matches("...");
            let text = tr(format!("已用于「{name}」"), format!("Used by {name}"));
            self.refused = Some((command, text));
            return cx.notify();
        }
        if let Some(conflict) = Snipeek::get(cx).hotkeys.conflict(&keys) {
            self.refused = Some((command, refusal(&keys, conflict, cx)));
            return cx.notify();
        }
        self.set_keys(command, Some(keys), cx);
    }

    /// The value of a setting, which opens the list of all it can have.
    fn select<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        choices: Vec<(T, SharedString)>,
        chosen: T,
        choose: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const TICK: f32 = 14.;
        let theme = Theme::get(cx);
        let height = if touch::now_roomy() { 38. } else { 28. };
        let at = choices.iter().position(|(value, _)| *value == chosen);
        let label = at.map(|at| choices[at].1.clone()).unwrap_or_default();
        let open = self.menu.as_ref().filter(|menu| menu.id == id);
        let list = open.map(|menu| {
            let items = choices.iter().enumerate().map(|(index, (_, label))| {
                let choose = menu.choose.clone();
                let tick = div().size(px(TICK)).flex_none();
                div()
                    .id(("choice", index))
                    .h(px(height))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(24.))
                    .rounded(px(RADIUS))
                    .when(index == menu.lit, |item| item.bg(theme.track))
                    .child(label.clone())
                    .child(tick.when(at == Some(index), |tick| {
                        tick.child(icon(IconName::Check, TICK))
                    }))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(menu) = this.menu.as_mut().filter(|menu| menu.lit != index) {
                            menu.lit = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        choose(this, index, window, cx);
                    }))
            });
            let list = ui::panel(cx)
                .p(px(4.))
                .min_w(px(128.))
                .text_size(px(13.))
                .line_height(px(18.))
                .occlude()
                .children(items);
            // Under the button, or over it where the window ends.
            let edge = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(height)));
            let list = anchored()
                .anchor(Anchor::TopRight)
                .position_mode(AnchoredPositionMode::Local)
                .attach(edge, Anchor::BottomRight)
                .offset(point(px(0.), px(4.)))
                .child(motion::appear(list, (id, 1usize), 0.));
            div()
                .absolute()
                .right_0()
                .top_0()
                .child(deferred(list).with_priority(2))
        });
        let count = choices.len();
        let values: Vec<T> = choices.into_iter().map(|(value, _)| value).collect();
        let choose: Choose = Rc::new(move |this, index, window, cx| {
            this.menu = None;
            choose(this, values[index], window, cx);
            cx.notify();
        });
        let button = div()
            .id(id)
            .h(px(height))
            .pl(px(10.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(RADIUS))
            .when(list.is_some(), |button| button.bg(theme.hover))
            .hover(|style| style.bg(theme.hover))
            .child(label)
            .child(icon(IconName::ChevronDown, 14.).text_color(theme.muted))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(Menu {
                    id,
                    count,
                    lit: at.unwrap_or_default(),
                    choose: choose.clone(),
                });
                cx.notify();
            }));
        // The arrow stands where the other controls end.
        div()
            .relative()
            .flex_none()
            .mr(px(-6.))
            .child(button)
            .children(list)
            .into_any_element()
    }

    fn general(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = Snipeek::get(cx).settings.clone();
        let language = self.select(
            "language",
            vec![
                (Language::System, tr("跟随系统", "System").into()),
                (Language::Chinese, "简体中文".into()),
                (Language::English, "English".into()),
            ],
            settings.language,
            |this, language, window, cx| {
                lang::set(language);
                window.set_window_title(tr("设置", "Settings"));
                this.change(|settings| settings.language = language, cx);
                app::refresh_menu(cx);
            },
            cx,
        );
        let view = cx.entity();
        let theme = segments(
            "theme",
            [
                (
                    ThemeChoice::System,
                    IconName::Monitor,
                    tr("跟随系统", "System").into(),
                ),
                (
                    ThemeChoice::Light,
                    IconName::Sun,
                    tr("浅色", "Light").into(),
                ),
                (ThemeChoice::Dark, IconName::Moon, tr("深色", "Dark").into()),
            ],
            settings.theme,
            move |theme, _, cx| {
                Theme::apply(theme, cx);
                view.update(cx, |this, cx| this.change(|s| s.theme = theme, cx));
            },
            cx,
        );
        let mut times = vec![7, 30, 90];
        if settings.keep_days > 0 && !times.contains(&settings.keep_days) {
            times.push(settings.keep_days);
            times.sort();
        }
        let days = |days| (days, tr(format!("{days}天"), format!("{days} days")).into());
        let mut times: Vec<(u32, SharedString)> = times.into_iter().map(days).collect();
        times.push((0, tr("永久", "Forever").into()));
        let keep = self.select(
            "keep",
            times,
            settings.keep_days,
            |this, days, _, cx| this.change(|settings| settings.keep_days = days, cx),
            cx,
        );
        let at_login = login::is_enabled();
        let (count, used) = self.usage.unwrap_or_default();
        let used = match (self.usage, count) {
            (None, _) => String::new(),
            (_, 0) => tr("暂无截图", "No captures yet").into(),
            _ => tr(
                format!("{count}张截图，共{}", file_size(used)),
                format!("{count} captures, {}", file_size(used)),
            ),
        };
        let clear = ui::text_button("clear", tr("清空...", "Clear..."), Weight::Plain, cx)
            .when(count == 0, |button| button.opacity(0.4))
            .when(count > 0, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.clear_history(window, cx)))
            });
        let home = Snipeek::get(cx).home.clone();
        let link = folder_link("home-link", home.clone(), cx);
        let open = ui::text_button("home", tr("打开", "Open"), Weight::Plain, cx)
            .on_click(move |_, _, cx| open_folder(&home, cx));
        vec![
            group(
                "",
                vec![
                    toggle(
                        "login",
                        tr("登录时打开", "Open at login"),
                        "",
                        at_login,
                        cx.listener(move |_, _, _, cx| {
                            if let Err(error) = login::set_enabled(!at_login) {
                                let what =
                                    tr("未能更改登录时打开", "Couldn’t change opening at login");
                                output::failed(what, &error, cx);
                            }
                            cx.notify();
                        }),
                        cx,
                    ),
                    row(tr("语言", "Language"), None, language, cx),
                    row(tr("外观", "Appearance"), None, theme, cx),
                ],
                cx,
            ),
            group(
                tr("历史记录", "History"),
                vec![
                    row(
                        tr("保留时间", "Keep captures"),
                        note(tr(
                            "到期后，将在下次打开 Snipeek 时删除。",
                            "Older ones are deleted next time Snipeek opens.",
                        )),
                        keep,
                        cx,
                    ),
                    row(tr("已用空间", "Storage"), note(used), clear, cx),
                    row(tr("所在位置", "Location"), Some(link), open, cx),
                ],
                cx,
            ),
        ]
    }

    /// Finds out how much room the history takes, off the main thread.
    fn measure(&mut self, cx: &mut Context<Self>) {
        let history = Snipeek::get(cx).history.clone();
        cx.spawn(async move |this, cx| {
            let size = cx
                .background_spawn(async move { history.lock().unwrap().size() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.usage = size.ok();
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            tr("清空历史记录？", "Clear history?"),
            Some(tr("清空后，将无法恢复。", "You can’t undo this.")),
            &[tr("清空", "Clear"), tr("取消", "Cancel")],
            cx,
        );
        let history = Snipeek::get(cx).history.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let cleared = cx
                .background_spawn(async move { history.lock().unwrap().delete_before(i64::MAX) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = cleared {
                    let what = tr("未能清空历史记录", "Couldn’t clear history");
                    output::failed(what, &error, cx);
                }
                this.measure(cx);
                cx.defer(app::history_changed);
            });
        })
        .detach();
    }

    fn shortcuts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let of_the_system = system_keys::can_be_taken().then(|| {
            let row = self.system_keys_row(cx);
            group("", vec![row], cx)
        });
        let mut group = |heading: &'static str, commands: &[Command]| {
            let rows = commands.iter().map(|command| self.keys_row(*command, cx));
            let rows = rows.collect();
            group(heading, rows, cx)
        };
        let own = [
            group(
                tr("截图和录屏", "Capture and record"),
                &[
                    Command::Capture,
                    Command::Screen,
                    Command::DelayedCapture,
                    Command::Text,
                    Command::Translate,
                    Command::Measure,
                    Command::LongCapture,
                    Command::Record,
                ],
            ),
            group(tr("贴图", "Pins"), &[Command::Pin, Command::TogglePins]),
            group(tr("其他", "Other"), &[Command::History, Command::Settings]),
        ];
        of_the_system.into_iter().chain(own).collect()
    }

    /// Whether the keys macOS has for screenshots open Snipeek instead.
    fn system_keys_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let danger = Theme::get(cx).danger;
        let snipeek = Snipeek::get(cx);
        let on = snipeek.settings.system_keys;
        let conflicts = &snipeek.system_keys.conflicts;
        let troubles = conflicts.iter().map(|(keys, conflict)| {
            let trouble = refusal(keys, *conflict, cx);
            div().text_color(danger).child(trouble)
        });
        let about = div()
            .child(tr(
                "开启后，⇧⌘3 全屏截图，⇧⌘4 截图，⇧⌘5 录屏。退出后恢复为系统截图。",
                "⇧⌘3 captures the whole screen, ⇧⌘4 captures and ⇧⌘5 records with Snipeek. macOS gets them back when Snipeek quits.",
            ))
            .children(troubles);
        row(
            tr("接管系统截图键", "Use macOS’s screenshot keys"),
            Some(about.into_any_element()),
            ui::switch("system-keys", on, cx),
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.listening.is_some() {
                this.stop_listening(cx);
            }
            this.refused = None;
            cx.defer(move |cx| system_keys::set(!on, cx));
        }))
    }

    fn keys_row(&self, command: Command, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let Snipeek {
            settings,
            conflicts,
            ..
        } = Snipeek::get(cx);
        let keys = settings.shortcuts.get(&command);
        // Two shortcuts side by side would look like one that is long. What the switch above gives
        // is told there.
        let mut taken = settings.taken_keys();
        let taken = taken.find(|(other, _)| *other == command);
        let shown_keys = keys.map(String::as_str).or(taken.map(|(_, keys)| keys));
        let listening = self.listening == Some(command);
        let trouble: String = match &self.refused {
            Some((refused, text)) if *refused == command => text.clone(),
            _ if listening => String::new(),
            _ => conflicts
                .get(&command)
                .map(|conflict| in_use(*conflict).into())
                .unwrap_or_default(),
        };
        let trouble = (!trouble.is_empty()).then(|| {
            let line = div().text_color(theme.danger).child(trouble);
            motion::appear(line, ("trouble", command as usize), -4.).into_any_element()
        });
        let shown = match shown_keys {
            _ if listening => div().child(tr("请按下快捷键", "Press the keys")),
            Some(keys) => ui::key_caps(shortcut::caps(keys), cx),
            None => div().child(tr("未设置", "Not set")),
        };
        let field = div()
            .id(("keys", command as usize))
            .h(px(if touch::now_roomy() { 38. } else { 30. }))
            .px(px(if listening { 10. } else { 4. }))
            .flex()
            .items_center()
            .rounded(px(RADIUS + 1.))
            .border_1()
            .border_color(if listening {
                theme.text
            } else {
                gpui::transparent_black()
            })
            .text_color(if shown_keys.is_some() && !listening {
                theme.text
            } else {
                theme.muted
            })
            .hover(|style| style.bg(theme.hover))
            .active(|style| style.bg(theme.track))
            .child(shown)
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.listening == Some(command) {
                    this.stop_listening(cx);
                } else {
                    this.listen(command, window, cx);
                }
            }));
        let clear = IconButton::new(
            ("clear", command as usize),
            IconName::X,
            tr("清除", "Clear"),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.set_keys(command, None, cx)));
        let name = SharedString::from(command.id());
        // It comes up with the mouse, which a finger does not have.
        let clear = (keys.is_some() && !listening).then(|| {
            div()
                .when(!touch::is_recent(), |clear| {
                    clear
                        .invisible()
                        .group_hover(name.clone(), |style| style.visible())
                })
                .opacity(0.6)
                .child(clear)
        });
        let controls = div()
            .flex()
            .items_center()
            .gap(px(2.))
            // The keys stand where the other controls end.
            .when(!listening, |controls| controls.mr(px(-5.)))
            .children(clear)
            .child(field);
        row(
            app::title(command).trim_end_matches("..."),
            trouble,
            controls,
            cx,
        )
        .group(name)
    }

    fn capture(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = Snipeek::get(cx).settings.clone();
        let save_all = settings.save_all;
        let option = |id: &'static str,
                      label: &'static str,
                      about: &'static str,
                      which: fn(&mut Settings) -> &mut bool,
                      cx: &mut Context<Self>| {
            let on = *which(&mut settings.clone());
            let set = cx.listener(move |this, _: &ClickEvent, _: &mut Window, cx| {
                this.change(|settings| *which(settings) = !on, cx)
            });
            toggle(id, label, about, on, set, cx)
        };
        let pointer = option(
            "pointer",
            tr("截取鼠标指针", "Include mouse pointer"),
            "",
            |settings| &mut settings.show_pointer,
            cx,
        );
        let hdr = option(
            "hdr",
            tr("保留 HDR 高光", "Keep HDR highlights"),
            match settings.file_type.has_light() {
                true => tr(
                    "画面中有 HDR 照片或视频时，图片在 HDR 屏幕上显示原来的亮度。",
                    "HDR photos and videos in captures keep their full brightness.",
                ),
                false => tr(
                    "画面中有 HDR 照片或视频时，另存一份 HEIC，在 HDR 屏幕上显示原来的亮度。",
                    "Also saves a HEIC when HDR photos or videos are on screen, at full brightness.",
                ),
            },
            |settings| &mut settings.hdr,
            cx,
        );
        let thumbnail = option(
            "thumbnail",
            tr("完成后显示缩略图", "Show thumbnail after capture"),
            tr(
                "可以把图片直接拖到其他应用。",
                "Drag it straight into other apps.",
            ),
            |settings| &mut settings.show_thumbnail,
            cx,
        );
        let scrolls = option(
            "long-scrolls",
            tr("长截图自动滚动", "Scroll long captures automatically"),
            tr(
                "关闭后，由你自己滚动页面。",
                "When off, you scroll the page yourself.",
            ),
            |settings| &mut settings.long_scrolls,
            cx,
        );
        let delays = [3, 5, 10].map(|delay| {
            let label = tr(format!("{delay}秒"), format!("{delay} seconds"));
            (delay, label.into())
        });
        let delay = self.select(
            "delay",
            delays.into(),
            settings.delay,
            |this, delay, _, cx| {
                this.change(|settings| settings.delay = delay, cx);
                app::refresh_menu(cx);
            },
            cx,
        );
        let quality = settings.file_type.has_quality().then(|| {
            let quality = self.select(
                "quality",
                vec![
                    (60, tr("低", "Low").into()),
                    (75, tr("中", "Medium").into()),
                    (90, tr("高", "High").into()),
                    (100, tr("最高", "Best").into()),
                ],
                settings.quality,
                |this, quality, _, cx| this.change(|settings| settings.quality = quality, cx),
                cx,
            );
            row(tr("图片质量", "Quality"), None, quality, cx)
        });
        let file_type = self.select(
            "file-type",
            vec![
                (FileType::Png, "PNG".into()),
                (FileType::Jpeg, "JPEG".into()),
                (FileType::Webp, "WebP".into()),
                (FileType::Heic, "HEIC".into()),
            ],
            settings.file_type,
            |this, kind, _, cx| this.change(|settings| settings.file_type = kind, cx),
            cx,
        );
        let formats = [
            ColorFormat::Hex,
            ColorFormat::Rgb,
            ColorFormat::Hsl,
            ColorFormat::Oklch,
        ];
        let formats = formats.map(|format| (format, format_name(format).into()));
        let format = self.select(
            "format",
            formats.into(),
            settings.color_format,
            |this, format, _, cx| this.change(|settings| settings.color_format = format, cx),
            cx,
        );
        let unit = self.select(
            "unit",
            vec![
                (false, tr("界面大小", "Points").into()),
                (true, tr("图片大小", "Pixels").into()),
            ],
            settings.pixels,
            |this, pixels, _, cx| this.change(|settings| settings.pixels = pixels, cx),
            cx,
        );
        let mut saving = vec![
            toggle(
                "save-all",
                tr("自动保存到本地", "Save automatically"),
                tr(
                    "开启后，复制或贴图时也会保存一份到本地。",
                    "Also saves a file whenever you copy or pin.",
                ),
                save_all,
                cx.listener(move |this, _, _, cx| {
                    this.change(|settings| settings.save_all = !save_all, cx)
                }),
                cx,
            ),
            folder_row(cx),
            self.name_row(cx),
            row(
                tr("图片格式", "File type"),
                note(tr(
                    "PNG 和 WebP 无损，JPEG 和 HEIC 文件更小。",
                    "PNG and WebP are exact, JPEG and HEIC are smaller.",
                )),
                file_type,
                cx,
            ),
        ];
        saving.extend(quality);
        saving.push(hdr);
        vec![
            group(
                tr("截图", "Capture"),
                vec![
                    pointer,
                    row(tr("延时截图", "Delayed capture"), None, delay, cx),
                    scrolls,
                    thumbnail,
                ],
                cx,
            ),
            group(tr("保存", "Saving"), saving, cx),
            group(
                tr("测量和取色", "Measuring and colors"),
                vec![
                    row(
                        tr("尺寸显示", "Show sizes in"),
                        note(tr("设计稿一般用界面大小。", "Designs usually use points.")),
                        unit,
                        cx,
                    ),
                    row(tr("颜色格式", "Color format"), None, format, cx),
                ],
                cx,
            ),
            self.backdrop(cx),
        ]
    }

    /// The pattern of the names of files, with an example and the parts that can be put into it.
    fn name_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let settings = &Snipeek::get(cx).settings;
        let about = About {
            app: tr("微信", "Safari"),
            title: tr("聊天", "Apple"),
            size: (1200, 800),
        };
        let example = output::name(&settings.file_name, &about, &chrono::Local::now());
        let example = format!("{example}.{}", settings.file_type.extension());
        let field = div()
            .w(px(250.))
            .h(px(if touch::now_roomy() { 38. } else { 28. }))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(RADIUS))
            .bg(theme.track)
            .child(self.file_name.clone());
        let parts = [
            ("{date}", tr("日期", "Date")),
            ("{time}", tr("时间", "Time")),
            ("{app}", tr("应用", "App")),
            ("{title}", tr("窗口标题", "Window title")),
            ("{width}", tr("宽", "Width")),
            ("{height}", tr("高", "Height")),
        ];
        let parts = parts.map(|(part, label)| {
            div()
                .id(part)
                .h(px(if touch::now_roomy() { 34. } else { 22. }))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(RADIUS))
                .border_1()
                .border_color(theme.line)
                .text_size(px(12.))
                .text_color(theme.muted)
                .hover(|style| style.bg(theme.hover).text_color(theme.text))
                .active(|style| style.bg(theme.track))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.file_name.update(cx, |input, cx| {
                        if input.selection().is_empty() {
                            let caret = past_part(input.text(), input.head());
                            input.put_caret(caret, false, cx);
                        }
                        input.insert(part, cx);
                    });
                    window.focus(&this.file_name.focus_handle(cx), cx);
                }))
        });
        let head = row(tr("文件名称", "File name"), note(example), field, cx).pb(px(4.));
        div().id("name-row").child(head).child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(4.))
                .pb(px(12.))
                .children(parts),
        )
    }

    /// The background that can be put behind a capture, with a picture of how it will look.
    fn backdrop(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let backdrop = Snipeek::get(cx).settings.backdrop;
        let colors =
            div()
                .flex()
                .gap(px(2.))
                .mr(px(-4.))
                .children(BACKDROPS.into_iter().enumerate().map(|(index, color)| {
                    div()
                        .id(("backdrop", index))
                        .size(px(28.))
                        .p(px(3.))
                        .rounded_full()
                        .border_1()
                        .border_color(if backdrop.color == color {
                            theme.text
                        } else {
                            gpui::transparent_black()
                        })
                        .child(
                            div()
                                .size_full()
                                .rounded_full()
                                .border_1()
                                .border_color(theme.line)
                                .bg(toolbar::rgb_of(color)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(|settings| settings.backdrop.color = color, cx)
                        }))
                }));
        let padding = self.select(
            "padding",
            vec![
                (24, tr("窄", "Small").into()),
                (48, tr("中", "Medium").into()),
                (80, tr("宽", "Large").into()),
            ],
            backdrop.padding as i32,
            |this, padding, _, cx| {
                this.change(|settings| settings.backdrop.padding = padding as f32, cx)
            },
            cx,
        );
        // A capture of 480 by 200 points at 40%.
        let small = 0.4;
        let bar = |width: f32, color: u32| {
            div()
                .w(px(width))
                .h(px(5.))
                .rounded_full()
                .bg(gpui::rgb(color))
        };
        let sheet = div()
            .w(px(480. * small))
            .h(px(200. * small))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(10. * small))
            .bg(gpui::white())
            .when(backdrop.shadow, |sheet| sheet.shadow(ui::sheet_shadow()))
            .child(bar(64., 0xa1a1aa))
            .child(bar(150., 0xe4e4e7))
            .child(bar(120., 0xe4e4e7));
        let around = div()
            .flex_none()
            .rounded(px(3.))
            .bg(toolbar::rgb_of(backdrop.color))
            .child(sheet)
            .with_spring(
                "around",
                motion::slide().to(px(backdrop.padding * small)),
                |around, padding| around.p(padding),
            );
        let example = div()
            .h(px(172.))
            .mt(px(8.))
            .mb(px(4.))
            .flex()
            .items_center()
            .justify_center()
            // Every color of the background stands out from this one.
            .bg(theme.track)
            .rounded(px(RADIUS + 4.))
            .child(around);
        let (shadow, color) = (backdrop.shadow, tr("颜色", "Color"));
        let rows = vec![
            row(color, None, colors, cx),
            row(tr("边距", "Padding"), None, padding, cx),
            toggle(
                "shadow",
                tr("阴影", "Shadow"),
                "",
                shadow,
                cx.listener(move |this, _, _, cx| {
                    this.change(|settings| settings.backdrop.shadow = !shadow, cx)
                }),
                cx,
            ),
        ];
        section(tr("背景", "Background"))
            .child(example)
            .children(lined(rows, cx))
            .into_any_element()
    }

    fn record(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = Snipeek::get(cx).settings.clone();
        let option = |id: &'static str,
                      label: &'static str,
                      which: fn(&mut Settings) -> &mut bool,
                      cx: &mut Context<Self>| {
            let on = *which(&mut settings.clone());
            let set = cx.listener(move |this, _: &ClickEvent, _: &mut Window, cx| {
                this.change(|settings| *which(settings) = !on, cx)
            });
            toggle(id, label, "", on, set, cx)
        };
        let audio = option(
            "audio",
            tr("录制电脑声音", "Record computer audio"),
            |settings| &mut settings.record_audio,
            cx,
        );
        let microphone = option(
            "microphone",
            tr("录制麦克风", "Record microphone"),
            |settings| &mut settings.record_microphone,
            cx,
        );
        let clicks = option(
            "clicks",
            tr("显示鼠标点击", "Show mouse clicks"),
            |settings| &mut settings.record_clicks,
            cx,
        );
        let pointer = option(
            "pointer",
            tr("录制鼠标指针", "Record mouse pointer"),
            |settings| &mut settings.record_pointer,
            cx,
        );
        let frames = recorder::FRAMES.map(|frames| (frames, frames.to_string().into()));
        let frames = self.select(
            "frames",
            frames.into(),
            settings.record_frames,
            |this, frames, _, cx| this.change(|settings| settings.record_frames = frames, cx),
            cx,
        );
        let sharp = self.select(
            "sharp",
            vec![
                (true, tr("高清", "Sharp").into()),
                (false, tr("标准", "Standard").into()),
            ],
            settings.record_sharp,
            |this, sharp, _, cx| this.change(|settings| settings.record_sharp = sharp, cx),
            cx,
        );
        let picture = vec![
            row(
                tr("清晰度", "Sharpness"),
                note(tr("标准的文件更小。", "Standard makes smaller files.")),
                sharp,
                cx,
            ),
            row(
                tr("每秒帧数", "Frames per second"),
                note(tr("帧数越高，画面越流畅。", "More frames look smoother.")),
                frames,
                cx,
            ),
            pointer,
            clicks,
        ];
        vec![
            group(tr("声音", "Audio"), vec![audio, microphone], cx),
            group(tr("画面", "Picture"), picture, cx),
            group(tr("保存", "Saving"), vec![folder_row(cx)], cx),
        ]
    }

    fn access(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = Theme::get(cx);
        let state = |id: &'static str, given: bool, weight: Weight, ask: fn(&mut App)| {
            if given {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(theme.muted)
                    .child(icon(IconName::Check, 14.))
                    .child(tr("已开启", "On"))
                    .into_any_element()
            } else {
                ui::text_button(id, tr("前往设置", "Turn on"), weight, cx)
                    .on_click(move |_, _, cx| ask(cx))
                    .into_any_element()
            }
        };
        let screen = state("screen", capture::has_permission(), Weight::Strong, |cx| {
            capture::request_permission();
            cx.open_url(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            );
        });
        let control = state(
            "elements",
            elements::has_permission(),
            Weight::Plain,
            |cx| {
                elements::request_permission();
                cx.open_url(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                );
            },
        );
        vec![
            group(
                tr("必需", "Required"),
                vec![row(
                    tr("录屏", "Screen recording"),
                    note(tr(
                        "用于截图、录屏和识别文字。",
                        "For captures, recordings and text.",
                    )),
                    screen,
                    cx,
                )],
                cx,
            ),
            group(
                tr("可选", "Optional"),
                vec![row(
                    control_permission(),
                    note(tr(
                        "用于识别窗口里的按钮等内容，以及长截图时自动滚动。",
                        "For finding parts of windows and scrolling during long captures.",
                    )),
                    control,
                    cx,
                )],
                cx,
            ),
        ]
    }

    fn about(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        const ICON: f32 = 116.;
        let (theme, dense) = (Theme::get(cx), window.scale_factor());
        let tile = match theme.panel.l < 0.5 {
            true => logo::TILE_ON_DARK,
            false => logo::TILE,
        };
        if self.icon.as_ref().is_none_or(|(drawn, _)| *drawn != tile) {
            let icon = logo::icon((ICON * dense) as u32, tile);
            self.icon = icon.ok().map(|icon| (tile, Surface::new(&icon)));
        }
        let icon = self.icon.clone();
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if let Some((_, icon)) = &icon {
                    icon.paint(bounds.origin, 1. / dense, window);
                }
            },
        );
        let version = update::version();
        let version = tr(format!("版本 {version}"), format!("Version {version}"));
        let small = |text: String| div().text_size(px(12.)).text_color(theme.muted).child(text);
        let head = div()
            .flex()
            .flex_col()
            .items_center()
            .child(picture.size(px(ICON)))
            .child(
                div()
                    .pt(px(4.))
                    .pb(px(4.))
                    .text_size(px(20.))
                    .line_height(px(26.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Snipeek"),
            )
            .child(small(version))
            .children(self.updates(cx));
        let foot = small("© 2026 Kirk Lin".into()).absolute().bottom_0();
        let page = div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            // The middle for the eye is a little higher.
            .pb(px(TOP))
            .child(head)
            .child(foot);
        vec![page.into_any_element()]
    }

    /// Whether there is a new version, and what can be done about it.
    fn updates(&self, cx: &mut Context<Self>) -> Option<Div> {
        const WIDTH: f32 = 360.;
        let theme = Theme::get(cx);
        let Snipeek {
            updates, settings, ..
        } = Snipeek::get(cx);
        updates.source.as_ref()?;
        let line = |text: String| {
            div()
                .h(px(18.))
                .text_size(px(12.))
                .text_color(theme.muted)
                .child(text)
        };
        let place = div()
            .w(px(WIDTH))
            .pt(px(22.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.));
        if updates.is_fixed {
            return Some(place.child(line(update::hindrance().into())));
        }
        let text = match (&updates.state, &updates.ready) {
            (State::Looking, _) => tr("正在检查更新", "Checking for updates").into(),
            (State::Loading(version, percent), _) => tr(
                format!("正在下载 {version}，已完成{percent}%"),
                format!("Downloading {version}, {percent}% done"),
            ),
            (_, Some(ready)) => {
                let version = &ready.version;
                tr(
                    format!("{version} 已下载，退出后自动更新"),
                    format!("{version} will be installed when you quit"),
                )
            }
            (State::Quiet, None) => String::new(),
            (State::Latest, None) => tr("已是最新版本", "You have the latest version").into(),
            (State::NeedsSystem(version, system), None) => tr(
                format!("{version} 需要 macOS {system} 或更高版本"),
                format!("{version} needs macOS {system} or later"),
            ),
            (State::LookingFailed, None) => tr(
                "未能检查更新，请稍后再试",
                "Couldn’t check for updates. Try again later.",
            )
            .into(),
            (State::LoadingFailed(version), None) => tr(
                format!("未能下载 {version}，请稍后再试"),
                format!("Couldn’t download {version}. Try again later."),
            ),
        };
        let height = if touch::now_roomy() { 38. } else { 28. };
        // Takes as much space as the button, so that nothing moves.
        let part = match updates.state {
            State::Loading(_, percent) => Some(f32::from(percent) / 100.),
            State::Looking => Some(0.),
            _ => None,
        };
        let action = match (part, &updates.ready) {
            (Some(part), _) => {
                let track = div()
                    .w(px(160.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(theme.track)
                    .child(
                        div()
                            .h_full()
                            .w(relative(part))
                            .rounded_full()
                            .bg(theme.strong),
                    );
                div()
                    .h(px(height))
                    .flex()
                    .items_center()
                    .child(track)
                    .into_any_element()
            }
            (None, Some(_)) => {
                ui::text_button("update", tr("更新", "Update now"), Weight::Strong, cx)
                    .on_click(|_, _, cx| update::update_now(cx))
                    .into_any_element()
            }
            (None, None) => {
                let label = tr("检查更新", "Check for updates");
                ui::text_button("look", label, Weight::Plain, cx)
                    .on_click(|_, _, cx| update::look(true, cx))
                    .into_any_element()
            }
        };
        let on = settings.automatic_updates;
        let automatic = toggle(
            "automatic-updates",
            tr("自动更新", "Automatic updates"),
            tr(
                "开启后，新版本会在后台下载，退出 Snipeek 后更新。",
                "Downloads new versions in the background and installs them when you quit.",
            ),
            on,
            move |_, _, cx| {
                Snipeek::update_settings(cx, |settings| settings.automatic_updates = !on);
                cx.refresh_windows();
                update::look_if_due(cx);
            },
            cx,
        );
        Some(
            place.child(action).child(line(text)).child(
                automatic
                    .w_full()
                    .mt(px(14.))
                    .border_t_1()
                    .border_color(theme.line),
            ),
        )
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.listening.is_some() {
            self.stop_listening(cx);
        }
        (self.refused, self.menu) = (None, None);
        if page == Page::General {
            self.measure(cx);
        }
        self.page = page;
        cx.notify();
    }

    fn side(&self, cx: &mut Context<Self>) -> Div {
        /// The height of a page in the list, the space under it, and that between the groups.
        const ITEM: (f32, f32, f32) = (32., 2., 17.);
        let theme = Theme::get(cx);
        let snipeek = Snipeek::get(cx);
        let has_conflicts =
            !snipeek.conflicts.is_empty() || !snipeek.system_keys.conflicts.is_empty();
        // A dot says from any page that something here does not work or waits to be done.
        let dot = |page: Page| match page {
            Page::Shortcuts if has_conflicts => Some(theme.danger),
            Page::Access if !capture::has_permission() => Some(theme.danger),
            Page::About if snipeek.updates.ready.is_some() => Some(theme.chosen),
            _ => None,
        };
        let top = |index: usize| {
            let groups = if index >= SECOND { ITEM.2 } else { 0. };
            index as f32 * (ITEM.0 + ITEM.1) + groups
        };
        let index = Page::ALL.iter().position(|page| *page == self.page);
        let mark = div()
            .absolute()
            .w_full()
            .h(px(ITEM.0))
            .rounded(px(RADIUS + 2.))
            .bg(theme.track)
            .with_spring(
                "page-mark",
                motion::slide().to(px(top(index.unwrap_or_default()))),
                |mark, top| mark.top(top),
            );
        let line = div()
            .absolute()
            .top(px(top(SECOND) - (ITEM.2 + ITEM.1) / 2.))
            .left(px(10.))
            .right(px(10.))
            .h(px(1.))
            .bg(theme.line);
        let items = Page::ALL.into_iter().enumerate().map(|(index, page)| {
            let (name, picture) = page.name();
            div()
                .id(("page", page as usize))
                .absolute()
                .top(px(top(index)))
                .w_full()
                .h(px(ITEM.0))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(RADIUS + 2.))
                .when(page != self.page, |item| {
                    item.hover(|style| style.bg(theme.hover))
                })
                .child(icon(picture, 16.))
                .child(div().flex_1().child(name))
                .children(dot(page).map(|color| div().size(px(6.)).rounded_full().bg(color)))
                .on_click(cx.listener(move |this, _, _, cx| this.show(page, cx)))
        });
        div()
            .w(px(SIDE))
            .h_full()
            .flex_none()
            .bg(theme.sunken)
            .border_r_1()
            .border_color(theme.line)
            .child(ui::top_bar())
            .child(
                div()
                    .relative()
                    .mx(px(10.))
                    .child(mark)
                    .child(line)
                    .children(items),
            )
    }
}

fn in_use(conflict: Conflict) -> &'static str {
    match conflict {
        Conflict::System => tr("已被系统占用", "Used by macOS"),
        Conflict::OtherApp => tr("已被其他应用占用", "Used by another app"),
    }
}

/// Why keys that were just pressed are not taken.
fn refusal(keys: &str, conflict: Conflict, cx: &App) -> String {
    let is_among = SYSTEM_KEYS.iter().any(|(_, other)| *other == keys);
    let is_on = Snipeek::get(cx).settings.system_keys;
    let (keys, why) = (shortcut::label(keys), in_use(conflict));
    if conflict == Conflict::System && is_among && !is_on && system_keys::can_be_taken() {
        return tr(
            format!("{keys} {why}，请先开启「接管系统截图键」"),
            format!("Turn on “Use macOS’s screenshot keys” to use {keys}"),
        );
    }
    tr(
        format!("{keys} {why}"),
        format!("{keys}: {}", why.to_lowercase().replace("macos", "macOS")),
    )
}

fn choose_folder(cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(tr("选择", "Choose").into()),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = chosen.await else {
            return;
        };
        let Some(folder) = paths.into_iter().next() else {
            return;
        };
        cx.update(|cx| {
            Snipeek::update_settings(cx, |settings| settings.save_folder = folder);
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Where another part can go into the name of files: not in the middle of one like `{date}`.
fn past_part(name: &str, caret: usize) -> usize {
    let (before, after) = name.split_at(caret);
    let is_inside = before.rfind('{') > before.rfind('}');
    match after.find(['{', '}']) {
        Some(end) if is_inside && after[end..].starts_with('}') => caret + end + 1,
        _ => caret,
    }
}

/// A path with the home folder written as `~`.
fn short_path(path: &std::path::Path) -> String {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// Bytes the way the Finder counts them.
fn file_size(bytes: u64) -> String {
    let units = [(1_000_000_000, "GB"), (1_000_000, "MB"), (1_000, "KB")];
    for (size, unit) in units {
        if bytes >= size {
            let value = bytes as f64 / size as f64;
            let places = usize::from(value < 10.);
            return format!("{value:.places$} {unit}");
        }
    }
    format!("{bytes} B")
}

fn note(text: impl Into<SharedString>) -> Option<AnyElement> {
    let text = text.into();
    (!text.is_empty()).then(|| div().child(text).into_any_element())
}

/// A setting with its control on the right.
fn row(
    label: impl Into<SharedString>,
    note: Option<AnyElement>,
    control: impl IntoElement,
    cx: &App,
) -> Stateful<Div> {
    let theme = Theme::get(cx);
    let label = label.into();
    div()
        .id(ElementId::from(label.clone()))
        .min_h(px(50.))
        .py(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(24.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(label)
                .children(note.map(|note| {
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(theme.muted)
                        .child(note)
                })),
        )
        .child(control)
}

/// A setting that is on or off. All of the row takes the click.
fn toggle(
    id: &'static str,
    label: &'static str,
    about: &'static str,
    on: bool,
    change: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    row(label, note(about), ui::switch(id, on, cx), cx).on_click(change)
}

/// Where files go. The path opens the folder.
fn folder_row(cx: &App) -> Stateful<Div> {
    let link = folder_link(
        "folder-link",
        Snipeek::get(cx).settings.save_folder.clone(),
        cx,
    );
    let change = ui::text_button("folder", tr("更改...", "Change..."), Weight::Plain, cx)
        .on_click(|_, _, cx| choose_folder(cx));
    row(tr("保存位置", "Save to"), Some(link), change, cx)
}

/// The path of a folder, which opens it.
fn folder_link(id: &'static str, folder: PathBuf, cx: &App) -> AnyElement {
    let theme = Theme::get(cx);
    let path = short_path(&folder);
    let whole = SharedString::from(folder.display().to_string());
    div()
        .id(id)
        .max_w_full()
        .truncate()
        .hover(|style| style.text_color(theme.text).underline())
        .child(path)
        .tooltip(move |_, cx| ui::hint_view(whole.clone(), SharedString::default(), cx))
        .on_click(move |_, _, cx| open_folder(&folder, cx))
        .into_any_element()
}

fn open_folder(folder: &Path, cx: &mut App) {
    // The one for files is made with the first of them.
    match std::fs::create_dir_all(folder) {
        Ok(()) => cx.open_with_system(folder),
        Err(error) => {
            let what = tr("未能打开文件夹", "Couldn’t open the folder");
            output::failed(what, &error.into(), cx);
        }
    }
}

/// Settings that belong together, under a heading.
fn group(heading: &'static str, rows: Vec<Stateful<Div>>, cx: &App) -> AnyElement {
    section(heading)
        .children(lined(rows, cx))
        .into_any_element()
}

fn section(heading: &'static str) -> Div {
    let heading = (!heading.is_empty()).then(|| {
        div()
            .pt(px(14.))
            .pb(px(2.))
            .text_size(px(14.))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(heading)
    });
    div().flex().flex_col().flex_none().children(heading)
}

/// Rows with hairlines between them.
fn lined(rows: Vec<Stateful<Div>>, cx: &App) -> impl Iterator<Item = Stateful<Div>> {
    let line = Theme::get(cx).line;
    rows.into_iter()
        .enumerate()
        .map(move |(index, row)| row.when(index > 0, |row| row.border_t_1().border_color(line)))
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let theme = Theme::get(cx);
        let groups = match self.page {
            Page::General => self.general(cx),
            Page::Shortcuts => self.shortcuts(cx),
            Page::Capture => self.capture(cx),
            Page::Record => self.record(cx),
            Page::Access => self.access(cx),
            Page::About => self.about(window, cx),
        };
        let as_before = Snipeek::get(cx).settings.shortcuts == default_shortcuts();
        let reset = (self.page == Page::Shortcuts && !as_before).then(|| {
            let label = tr("恢复默认", "Restore defaults");
            ui::text_button("reset", label, Weight::Plain, cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.refused = None;
                    this.change(|settings| settings.shortcuts = default_shortcuts(), cx);
                    this.stop_listening(cx);
                },
            ))
        });
        let page = self.page as usize;
        let groups = div()
            .min_h(window.viewport_size().height - px(TOP))
            .flex()
            .flex_col()
            .gap(px(22.))
            .px(px(EDGE))
            .pt(px(8.))
            .pb(px(24.))
            .children(groups);
        // Takes the click that puts the choices away, so that it does nothing else.
        let shield = self.menu.is_some().then(|| {
            let close = |this: &mut Self, cx: &mut Context<Self>| {
                this.menu = None;
                cx.notify();
            };
            let shield = div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| close(this, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| close(this, cx)),
                );
            deferred(shield).with_priority(1)
        });
        div()
            .size_full()
            .relative()
            .flex()
            .bg(theme.panel)
            .text_color(theme.text)
            .text_size(px(13.))
            .line_height(px(18.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(self.side(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        ui::top_bar()
                            .px(px(EDGE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(theme.line)
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.page.name().0)
                            .children(reset.map(ui::in_top_bar)),
                    )
                    .child(
                        div()
                            .id(("content", page))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(motion::appear(groups, ("groups", page), 6.)),
                    ),
            )
            .children(shield)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_name_is_never_put_into_another() {
        let name = "{app} {date}";
        assert_eq!(past_part(name, 0), 0);
        assert_eq!(past_part(name, 1), 5);
        assert_eq!(past_part(name, 4), 5);
        assert_eq!(past_part(name, 5), 5);
        assert_eq!(past_part(name, 6), 6);
        assert_eq!(past_part(name, 9), 12);
        assert_eq!(past_part(name, 12), 12);
        // One that was never closed.
        assert_eq!(past_part("{app {date}", 3), 3);
    }

    #[test]
    fn sizes_are_written_the_way_the_finder_does() {
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(2_400), "2.4 KB");
        assert_eq!(file_size(42_300_000), "42 MB");
        assert_eq!(file_size(1_250_000_000), "1.2 GB");
    }
}

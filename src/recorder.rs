//! Recording a part of the screen.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, AppContext, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, Styled, Task, Window, WindowHandle, div, prelude::*, px,
};
use snipeek_core::Rect;
use snipeek_platform::record::{self, Options, Recording};
use snipeek_platform::{panel, video};
use snipeek_store::Settings;

use crate::app::{self, Snipeek};
use crate::float::{self, Border};
use crate::lang::tr;
use crate::theme::{RADIUS, Theme};
use crate::ui::{self, IconButton, IconName, Weight, divider};
use crate::{notice, output, touch, trim};

const PANEL: (f32, f32) = (520., 72.);
/// The frames in a second one can choose.
pub const FRAMES: [u32; 3] = [60, 30, 15];
const GIF_WIDTH: u32 = 960;
const GIF_FRAMES: u16 = 12;

enum State {
    Ready,
    /// The system is starting or ending the recording.
    Waiting,
    /// The recording itself is missing for as long as it takes to pause or to go on.
    Recording {
        recording: Option<Recording>,
        paused: bool,
    },
    Done(PathBuf),
    /// Turning the video into a GIF, and how far that is.
    Converting(f32),
}

pub struct Recorder {
    focus: FocusHandle,
    display: u32,
    area: Rect,
    state: State,
    seconds: u64,
    border: WindowHandle<Border>,
    _clock: Option<Task<()>>,
}

pub fn prepare(display: u32, area: Rect, frame: Rect, cx: &mut App) {
    let on_desktop = area.translate(frame.x, frame.y);
    let opened = float::border(on_desktop, cx).and_then(|border| {
        let place = float::beside(&on_desktop, PANEL.0, PANEL.1);
        float::floating(place, false, cx, |window, cx| {
            let view = cx.new(|cx| Recorder {
                focus: cx.focus_handle(),
                display,
                area,
                state: State::Ready,
                seconds: 0,
                border,
                _clock: None,
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
    });
    match opened {
        Ok(window) => Snipeek::update(cx, |snipeek| snipeek.recorder = Some(window)),
        Err(error) => output::failed(tr("未能录屏", "Couldn’t record"), &error, cx),
    }
}

impl Focusable for Recorder {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Recorder {
    pub fn is_recording(&self) -> bool {
        matches!(self.state, State::Recording { .. })
    }

    /// What the shortcut does while the controls are open.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.state {
            State::Ready => self.start(window, cx),
            State::Recording { .. } => self.stop(window, cx),
            State::Done(_) => self.close(window, cx),
            State::Waiting | State::Converting(..) => {}
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state = State::Waiting;
        cx.notify();
        let (display_id, area) = (self.display, self.area);
        // Pins may well belong into the picture, the controls never do.
        let border = self
            .border
            .update(cx, |_, window, _| panel::window_id(window));
        let hidden_windows = [
            panel::window_id(window).ok(),
            border.ok().and_then(Result::ok),
        ];
        let settings = &Snipeek::get(cx).settings;
        let scale = if settings.record_sharp {
            window.scale_factor()
        } else {
            1.
        };
        let size = ((area.width * scale) as u32, (area.height * scale) as u32);
        let name = output::recording_name(size, settings);
        let options = output::free_path(&settings.save_folder, &name, "mp4").map(|path| Options {
            display_id,
            area,
            hidden_windows: hidden_windows.into_iter().flatten().collect(),
            frames_per_second: settings.record_frames.clamp(1, 120) as i32,
            sharp: settings.record_sharp,
            system_audio: settings.record_audio,
            microphone: settings.record_microphone,
            show_cursor: settings.record_pointer,
            show_clicks: settings.record_clicks,
            path,
        });
        cx.spawn_in(window, async move |this, cx| {
            let started = cx
                .background_spawn(async move { options.and_then(record::start) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| this.started(started, window, cx));
        })
        .detach();
    }

    fn started(
        &mut self,
        started: anyhow::Result<Recording>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match started {
            Ok(recording) => {
                self.state = State::Recording {
                    recording: Some(recording),
                    paused: false,
                };
                self.color_border(true, cx);
                cx.defer(app::refresh_menu);
                self._clock = Some(cx.spawn_in(window, async move |this, cx| {
                    loop {
                        let ticked = this.update(cx, |this, cx| this.tick(cx));
                        if ticked.is_err() {
                            return;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(250))
                            .await;
                    }
                }));
            }
            Err(error) => {
                self.state = State::Ready;
                cx.defer(move |cx| {
                    output::failed(tr("未能开始录屏", "Couldn’t start recording"), &error, cx)
                });
            }
        }
        cx.notify();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let State::Recording {
            recording: Some(recording),
            ..
        } = &self.state
        else {
            return;
        };
        let seconds = recording.seconds().max(0.) as u64;
        if seconds != self.seconds || seconds == 0 {
            self.seconds = seconds;
            app::set_status(Some(&clock(seconds)), cx);
            cx.notify();
        }
    }

    /// Red while the screen is recorded.
    fn color_border(&self, records: bool, cx: &mut Context<Self>) {
        let theme = Theme::get(cx);
        let color = if records { theme.danger } else { gpui::white() };
        let border = self.border;
        cx.defer(move |cx| {
            let _ = border.update(cx, |border, _, cx| border.set_color(color, cx));
        });
    }

    /// Pauses the recording or goes on with it.
    fn rest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Recording { recording, paused } = &mut self.state else {
            return;
        };
        let Some(mut taken) = recording.take() else {
            return;
        };
        *paused = !*paused;
        let pauses = *paused;
        self.color_border(!pauses, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (taken, result) = cx
                .background_spawn(async move {
                    let result = if pauses {
                        taken.pause()
                    } else {
                        taken.resume()
                    };
                    (taken, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let is_paused = taken.is_paused();
                if let State::Recording { recording, paused } = &mut this.state {
                    (*recording, *paused) = (Some(taken), is_paused);
                }
                this.color_border(!is_paused, cx);
                if let Err(error) = result {
                    let what = match pauses {
                        true => tr("未能暂停录屏", "Couldn’t pause the recording"),
                        false => tr("未能继续录屏", "Couldn’t go on recording"),
                    };
                    cx.defer(move |cx| output::failed(what, &error, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Recording { recording, .. } = &mut self.state else {
            return;
        };
        // In the middle of pausing there is nothing to stop yet.
        let Some(recording) = recording.take() else {
            return;
        };
        self.state = State::Waiting;
        self._clock = None;
        app::set_status(None, cx);
        cx.notify();
        let border = self.border;
        cx.defer(move |cx| {
            let _ = border.update(cx, |_, window, _| window.remove_window());
        });
        cx.spawn_in(window, async move |this, cx| {
            let stopped = cx.background_spawn(async move { recording.stop() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match stopped {
                    Ok(path) => this.state = State::Done(path),
                    Err(error) => {
                        this.close(window, cx);
                        cx.defer(move |cx| {
                            let what = tr("未能保存录屏", "Couldn’t save the recording");
                            output::failed(what, &error, cx)
                        });
                    }
                }
                cx.defer(app::refresh_menu);
                cx.notify();
            });
        })
        .detach();
    }

    fn convert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Done(video) = &self.state else {
            return;
        };
        let (video, gif) = (video.clone(), video.with_extension("gif"));
        self.state = State::Converting(0.);
        cx.notify();
        let (sender, progress) = async_channel::unbounded();
        cx.spawn_in(window, async move |this, cx| {
            let (source, target) = (video.clone(), gif.clone());
            let work = cx.background_spawn(async move {
                video::to_gif(&source, &target, GIF_FRAMES, GIF_WIDTH, |done| {
                    let _ = sender.try_send(done);
                })
            });
            while let Ok(done) = progress.recv().await {
                let shown = this.update(cx, |this, cx| {
                    this.state = State::Converting(done);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            let made = work.await;
            let _ = this.update(cx, |this, cx| {
                this.state = State::Done(if made.is_ok() { gif } else { video });
                cx.notify();
                if let Err(error) = made {
                    cx.defer(move |cx| {
                        output::failed(tr("未能转为 GIF", "Couldn’t make a GIF"), &error, cx)
                    });
                }
            });
        })
        .detach();
    }

    fn trim(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let State::Done(video) = &self.state {
            let video = video.clone();
            cx.defer(move |cx| trim::open(video, cx));
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let border = self.border;
        window.remove_window();
        cx.defer(move |cx| {
            let _ = border.update(cx, |_, window, _| window.remove_window());
            Snipeek::update(cx, |snipeek| snipeek.recorder = None);
            app::refresh_menu(cx);
        });
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" if matches!(self.state, State::Ready | State::Done(_)) => {
                self.close(window, cx)
            }
            "space" if self.is_recording() => self.rest(window, cx),
            "enter" | "space" => self.toggle(window, cx),
            _ => {}
        }
    }
}

/// Called when a part of a recording was saved. It is what the controls are about from then on.
pub fn trimmed(video: PathBuf, cx: &mut App) {
    let window = Snipeek::get(cx).recorder;
    let shown = window.is_some_and(|window| {
        let shown = window.update(cx, |recorder, _, cx| {
            let is_done = matches!(recorder.state, State::Done(_));
            if is_done {
                recorder.state = State::Done(video.clone());
                cx.notify();
            }
            is_done
        });
        shown.unwrap_or_default()
    });
    if !shown {
        notice::show_file(tr("已保存", "Saved"), video, cx);
    }
}

/// Seconds as `1:05`, or `1:01:05` from an hour on.
pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl Render for Recorder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let theme = Theme::get(cx);
        let settings = &Snipeek::get(cx).settings;
        let option = |id: &'static str,
                      icon,
                      hint: &'static str,
                      on: bool,
                      which: fn(&mut Settings) -> &mut bool| {
            IconButton::new(id, icon, hint)
                .chosen(on)
                .on_click(cx.listener(move |_, _, _, cx| {
                    Snipeek::update_settings(cx, |settings| {
                        let value = which(settings);
                        *value = !*value;
                    });
                    cx.notify();
                }))
        };
        let label = |text: String| div().px(px(8.)).child(text);
        // What is chosen is written on it, and a click goes on to the next choice.
        let choice =
            |id: &'static str, label: String, hint: &'static str, next: fn(&mut Settings)| {
                div()
                    .id(id)
                    .h(px(ui::side(touch::now_roomy())))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(RADIUS))
                    .hover(|style| style.bg(theme.hover))
                    .active(|style| style.bg(theme.line))
                    .child(label)
                    .tooltip(move |_, cx| ui::hint_view(hint.into(), SharedString::default(), cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        Snipeek::update_settings(cx, next);
                        cx.notify();
                    }))
            };
        let dot = |color| div().size(px(8.)).ml(px(8.)).rounded_full().bg(color);
        let close = || {
            IconButton::new("close", IconName::X, tr("关闭", "Close"))
                .keys("Esc")
                .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
        };
        let row = ui::panel(cx).p(px(3.)).flex().items_center().gap(px(2.));
        let row = match &self.state {
            State::Ready => row
                .child(option(
                    "audio",
                    IconName::Volume2,
                    tr("录制电脑声音", "Record computer audio"),
                    settings.record_audio,
                    |settings| &mut settings.record_audio,
                ))
                .child(option(
                    "microphone",
                    IconName::Mic,
                    tr("录制麦克风", "Record microphone"),
                    settings.record_microphone,
                    |settings| &mut settings.record_microphone,
                ))
                .child(option(
                    "clicks",
                    IconName::MousePointerClick,
                    tr("显示鼠标点击", "Show mouse clicks"),
                    settings.record_clicks,
                    |settings| &mut settings.record_clicks,
                ))
                .child(option(
                    "pointer",
                    IconName::MousePointer2,
                    tr("录制鼠标指针", "Record mouse pointer"),
                    settings.record_pointer,
                    |settings| &mut settings.record_pointer,
                ))
                .child(divider(cx))
                .child(choice(
                    "frames",
                    tr(
                        format!("{}帧", settings.record_frames),
                        format!("{} fps", settings.record_frames),
                    ),
                    tr("每秒帧数", "Frames per second"),
                    |settings| {
                        let own = settings.record_frames;
                        let at = FRAMES.iter().position(|frames| *frames == own);
                        let next = at.map_or(0, |at| (at + 1) % FRAMES.len());
                        settings.record_frames = FRAMES[next];
                    },
                ))
                .child(choice(
                    "sharp",
                    match settings.record_sharp {
                        true => tr("高清", "Sharp"),
                        false => tr("标准", "Standard"),
                    }
                    .into(),
                    tr("清晰度", "Sharpness"),
                    |settings| settings.record_sharp = !settings.record_sharp,
                ))
                .child(divider(cx))
                .child(close())
                .child(
                    ui::text_button("start", tr("开始录屏", "Record"), Weight::Strong, cx)
                        .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                ),
            State::Waiting => row
                .h(px(36.))
                .child(label(tr("请稍候", "One moment").into())),
            State::Recording { recording, paused } => row
                .child(dot(if *paused { theme.faint } else { theme.danger }))
                .child(label(clock(self.seconds)).min_w(px(52.)))
                .when(*paused, |row| {
                    row.child(label(tr("已暂停", "Paused").into()).text_color(theme.muted))
                })
                .child({
                    let (picture, hint) = match paused {
                        true => (IconName::Play, tr("继续", "Resume")),
                        false => (IconName::Pause, tr("暂停", "Pause")),
                    };
                    IconButton::new("rest", picture, hint)
                        .keys(tr("空格", "Space"))
                        .disabled(recording.is_none())
                        .on_click(cx.listener(|this, _, window, cx| this.rest(window, cx)))
                })
                .child(
                    ui::text_button("stop", tr("完成", "Stop"), Weight::Strong, cx)
                        .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx))),
                ),
            State::Done(path) => {
                let is_video = path.extension().is_some_and(|kind| kind == "mp4");
                let shown = path.clone();
                row.child(label(tr("已保存", "Saved").into()))
                    .when(is_video, |row| {
                        row.child(
                            ui::text_button("trim", tr("剪辑", "Trim"), Weight::Plain, cx)
                                .on_click(cx.listener(|this, _, window, cx| this.trim(window, cx))),
                        )
                        .child(
                            ui::text_button("gif", tr("转为 GIF", "Make GIF"), Weight::Plain, cx)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.convert(window, cx)),
                                ),
                        )
                    })
                    .child(
                        ui::text_button(
                            "reveal",
                            tr("在「访达」中显示", "Show in Finder"),
                            Weight::Plain,
                            cx,
                        )
                        .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                    )
                    .child(close())
            }
            State::Converting(done) => {
                let share = (done * 100.) as u32;
                row.h(px(36.)).child(label(tr(
                    format!("正在转为 GIF {share}%"),
                    format!("Making GIF {share}%"),
                )))
            }
        };
        div()
            .size_full()
            .px(px(float::MARGIN))
            .flex()
            .items_center()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_like_on_a_clock() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(65), "1:05");
        assert_eq!(clock(3665), "1:01:05");
    }
}

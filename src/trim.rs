//! Cutting off the start and the end of a recording.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, ClickEvent, Context, Div, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, Styled, Task, Window, canvas, div, prelude::*, px, rgba,
};
use snipeek_core::{Bitmap, Rect};
use snipeek_platform::video::{self, Film};

use crate::lang::tr;
use crate::recorder::{self, clock};
use crate::scrub::scrub;
use crate::surface::Surface;
use crate::theme::{RADIUS, Theme};
use crate::ui::{self, IconButton, IconName, Weight, icon};
use crate::{float, motion, output, touch};

/// The room for the picture, in points.
const SCREEN: (f32, f32) = (640., 360.);
const STRIP: f32 = 44.;
/// How wide the grips at both ends are.
const GRIP: f32 = 12.;
const PADDING: f32 = 12.;
const PICTURES: usize = 14;
/// The shortest part that can be kept, in seconds.
const SHORTEST: f64 = 0.2;
const FRAME: Duration = Duration::from_millis(33);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Start,
    End,
    Head,
}

struct Trim {
    focus: FocusHandle,
    video: PathBuf,
    seconds: f64,
    /// What is kept, and where in the video the picture is from.
    from: f64,
    to: f64,
    at: f64,
    held: Option<Held>,
    picture: Option<Surface>,
    strip: Vec<Surface>,
    /// Asks for the picture of a moment. Only the latest wish is followed.
    wishes: async_channel::Sender<f64>,
    playing: Option<Task<()>>,
    saving: bool,
    _pictures: Task<()>,
    _strip: Task<()>,
}

pub fn open(video: PathBuf, cx: &mut App) {
    cx.spawn(async move |cx| {
        let path = video.clone();
        let opened = cx
            .background_spawn(async move {
                let most = ((SCREEN.0 * 2.) as u32, (SCREEN.1 * 2.) as u32);
                let film = Film::open(&path, most, true)?;
                let first = film.picture(0.)?;
                anyhow::Ok((film, first))
            })
            .await;
        cx.update(|cx| {
            let shown = opened.and_then(|(film, first)| show(video, film, &first, cx));
            if let Err(error) = shown {
                let what = tr("未能打开录屏", "Couldn’t open the recording");
                output::failed(what, &error, cx);
            }
        });
    })
    .detach();
}

fn show(video: PathBuf, film: Film, first: &Bitmap, cx: &mut App) -> anyhow::Result<()> {
    let free = float::free_space(touch::pointer());
    let (width, height) = (
        SCREEN.0 + PADDING * 2. + 2. + float::MARGIN * 2.,
        SCREEN.1 + STRIP + 40. + PADDING * 4. + 2. + float::MARGIN * 2.,
    );
    let frame = Rect::new(
        free.x + (free.width - width) / 2.,
        free.y + ((free.height - height) / 2.).max(0.),
        width,
        height,
    );
    let picture = Surface::new(first);
    float::floating(frame, false, cx, |window, cx| {
        let view = cx.new(|cx| Trim::new(video, film, picture, window, cx));
        window.focus(&view.focus_handle(cx), cx);
        view
    })?;
    Ok(())
}

impl Focusable for Trim {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Trim {
    fn new(
        video: PathBuf,
        film: Film,
        picture: Surface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let seconds = film.seconds();
        let (wishes, asked) = async_channel::unbounded::<f64>();
        let mut film = Some(film);
        let pictures = cx.spawn_in(window, async move |this, cx| {
            while let Ok(mut at) = asked.recv().await {
                while let Ok(later) = asked.try_recv() {
                    at = later;
                }
                let Some(own) = film.take() else { return };
                let (own, picture) = cx
                    .background_spawn(async move {
                        let picture = own.picture(at);
                        (own, picture)
                    })
                    .await;
                film = Some(own);
                // There is none behind the last one, and the one that shows is as good.
                let Ok(picture) = picture else { continue };
                let shown = this.update_in(cx, |this, window, cx| {
                    let new = Some(Surface::new(&picture));
                    if let Some(old) = std::mem::replace(&mut this.picture, new) {
                        old.release(window, cx);
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        let path = video.clone();
        let strip = cx.spawn(async move |this, cx| {
            let (sender, made) = async_channel::unbounded();
            let work = cx.background_spawn(async move {
                let film = Film::open(&path, (0, (STRIP * 2.) as u32), false)?;
                for index in 0..PICTURES {
                    let at = seconds * (index as f64 + 0.5) / PICTURES as f64;
                    if sender.send(film.picture(at)?).await.is_err() {
                        break;
                    }
                }
                anyhow::Ok(())
            });
            while let Ok(picture) = made.recv().await {
                let added = this.update(cx, |this: &mut Self, cx| {
                    this.strip.push(Surface::new(&picture));
                    cx.notify();
                });
                if added.is_err() {
                    return;
                }
            }
            if let Err(error) = work.await {
                eprintln!("the video has no pictures: {error:#}");
            }
        });
        Self {
            focus: cx.focus_handle(),
            video,
            seconds,
            from: 0.,
            to: seconds,
            at: 0.,
            held: None,
            picture: Some(picture),
            strip: Vec::new(),
            wishes,
            playing: None,
            saving: false,
            _pictures: pictures,
            _strip: strip,
        }
    }

    fn look_at(&mut self, at: f64, cx: &mut Context<Self>) {
        self.at = at.clamp(0., self.seconds);
        let _ = self.wishes.try_send(self.at);
        cx.notify();
    }

    /// Follows the mouse, which is at a part of the strip from 0 to 1.
    fn drag(&mut self, part: f32, done: bool, cx: &mut Context<Self>) {
        self.playing = None;
        let at = f64::from(part) * self.seconds;
        let held = *self.held.get_or_insert_with(|| {
            let near = self.seconds * f64::from(GRIP * 1.5 / SCREEN.0);
            nearest(at, (self.from, self.to), near)
        });
        match held {
            Held::Start => self.from = at.min(self.to - SHORTEST).max(0.),
            Held::End => self.to = at.max(self.from + SHORTEST).min(self.seconds),
            Held::Head => {}
        }
        let shown = match held {
            Held::Start => self.from,
            Held::End => self.to,
            Held::Head => at.clamp(self.from, self.to),
        };
        self.look_at(shown, cx);
        if done {
            self.held = None;
        }
    }

    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing.take().is_some() {
            cx.notify();
            return;
        }
        if self.at < self.from || self.at >= self.to - 0.05 {
            self.at = self.from;
        }
        let (start, since) = (self.at, Instant::now());
        self.playing = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let goes_on = this.update(cx, |this, cx| {
                    let at = start + since.elapsed().as_secs_f64();
                    this.look_at(at.min(this.to), cx);
                    at < this.to
                });
                if !goes_on.unwrap_or_default() {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.playing = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Moves the end that was moved last, or the place the picture is from, by some seconds.
    fn step(&mut self, by: f64, cx: &mut Context<Self>) {
        self.playing = None;
        self.look_at((self.at + by).clamp(self.from, self.to), cx);
    }

    fn is_whole(&self) -> bool {
        self.from <= 0. && self.to >= self.seconds
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.is_whole() {
            return;
        }
        (self.saving, self.playing) = (true, None);
        cx.notify();
        let (video, range) = (self.video.clone(), (self.from, self.to));
        cx.spawn_in(window, async move |this, cx| {
            let saved = cx
                .background_spawn(async move {
                    let name = video.file_stem().unwrap_or_default().to_string_lossy();
                    let name = format!("{name} {}", tr("剪辑", "trimmed"));
                    let folder = video.parent().unwrap_or(&video);
                    let target = output::free_path(folder, &name, "mp4")?;
                    video::cut(&video, range, &target)?;
                    anyhow::Ok(target)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                cx.notify();
                match saved {
                    Ok(path) => {
                        this.close(window, cx);
                        cx.defer(move |cx| recorder::trimmed(path, cx));
                    }
                    Err(error) => cx.defer(move |cx| {
                        output::failed(tr("未能保存剪辑", "Couldn’t save the part"), &error, cx);
                    }),
                }
            });
        })
        .detach();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for picture in self.strip.drain(..).chain(self.picture.take()) {
            picture.release(window, cx);
        }
        window.remove_window();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let step = if event.keystroke.modifiers.shift {
            1.
        } else {
            0.1
        };
        match event.keystroke.key.as_str() {
            "escape" if !self.saving => self.close(window, cx),
            "enter" => self.save(window, cx),
            "space" => self.play(window, cx),
            "left" => self.step(-step, cx),
            "right" => self.step(step, cx),
            // As in every program for cutting videos.
            "i" => {
                self.from = self.at.min(self.to - SHORTEST).max(0.);
                cx.notify();
            }
            "o" => {
                self.to = self.at.max(self.from + SHORTEST).min(self.seconds);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn strip(&self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let pictures = self.strip.clone();
        let painting = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let width = SCREEN.0 / PICTURES as f32;
                for (index, picture) in pictures.iter().enumerate() {
                    let (across, down) = picture.size();
                    // Each fills its place, and what is too much is cut off on both sides.
                    let zoom = (width / across).max(STRIP / down);
                    let left = bounds.left() + px(width * index as f32);
                    let area = gpui::Bounds::new(
                        gpui::point(left, bounds.top()),
                        gpui::size(px(width), px(STRIP)),
                    );
                    let origin = gpui::point(
                        left + px((width - across * zoom) / 2.),
                        bounds.top() + px((STRIP - down * zoom) / 2.),
                    );
                    window.with_content_mask(Some(gpui::ContentMask { bounds: area }), |window| {
                        picture.paint(origin, zoom, window);
                    });
                }
            },
        );
        let place = |at: f64| (at / self.seconds) as f32 * SCREEN.0;
        let (from, to, at) = (place(self.from), place(self.to), place(self.at));
        let veil = |left: f32, width: f32| {
            div()
                .absolute()
                .left(px(left))
                .top_0()
                .w(px(width.max(0.)))
                .h_full()
                .bg(rgba(0x000000a6))
        };
        let grip = |left: f32, picture: IconName| {
            div()
                .absolute()
                .left(px(left))
                .top_0()
                .w(px(GRIP))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0xffffffff))
                .text_color(rgba(0x18181bff))
                .child(icon(picture, 12.))
        };
        let line = |top: bool| {
            let line = div()
                .absolute()
                .left(px(from))
                .w(px(to - from))
                .h(px(2.))
                .bg(rgba(0xffffffff));
            if top { line.top_0() } else { line.bottom_0() }
        };
        let this = cx.entity();
        let track = scrub("strip", move |spot, _, cx| {
            this.update(cx, |this, cx| this.drag(spot.x, spot.done, cx));
        });
        div()
            .relative()
            .w(px(SCREEN.0))
            .h(px(STRIP))
            .rounded(px(RADIUS))
            .overflow_hidden()
            .bg(theme.track)
            .child(painting.absolute().size_full())
            .child(veil(0., from))
            .child(veil(to, SCREEN.0 - to))
            .child(line(true))
            .child(line(false))
            .child(grip(from.min(SCREEN.0 - GRIP * 2.), IconName::ChevronLeft))
            .child(grip((to - GRIP).max(GRIP), IconName::ChevronRight))
            .when(self.held.is_none(), |strip| {
                strip.child(
                    div()
                        .absolute()
                        .left(px((at - 1.).clamp(from, to - 2.)))
                        .top_0()
                        .w(px(2.))
                        .h_full()
                        .bg(theme.danger),
                )
            })
            .child(track.absolute().size_full())
    }
}

/// What the mouse takes hold of at a moment of the video.
fn nearest(at: f64, (from, to): (f64, f64), near: f64) -> Held {
    let (first, last) = ((at - from).abs(), (at - to).abs());
    if first.min(last) > near {
        Held::Head
    } else if first < last || (first == last && at < from) {
        Held::Start
    } else {
        Held::End
    }
}

/// Seconds as `0:05.3`.
fn exact(seconds: f64) -> String {
    let tenths = (seconds * 10.).round() as u64;
    format!("{}.{}", clock(tenths / 10), tenths % 10)
}

impl Render for Trim {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let theme = Theme::get(cx);
        let picture = self.picture.clone();
        let screen = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let Some(picture) = picture else { return };
                let (across, down) = picture.size();
                let zoom = (SCREEN.0 / across).min(SCREEN.1 / down);
                let origin = gpui::point(
                    bounds.left() + px((SCREEN.0 - across * zoom) / 2.),
                    bounds.top() + px((SCREEN.1 - down * zoom) / 2.),
                );
                picture.paint(origin, zoom, window);
            },
        );
        let (play, hint) = match self.playing {
            Some(_) => (IconName::Pause, tr("暂停", "Pause")),
            None => (IconName::Play, tr("播放", "Play")),
        };
        let times = format!("{} / {}", exact(self.at), exact(self.seconds));
        let kept = exact(self.to - self.from);
        let kept: SharedString = match self.saving {
            true => tr("正在保存", "Saving").into(),
            false => tr(format!("保留 {kept}"), format!("Keeps {kept}")).into(),
        };
        let can_save = !self.saving && !self.is_whole();
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                IconButton::new("play", play, hint)
                    .keys(tr("空格", "Space"))
                    .on_click(cx.listener(|this, _, window, cx| this.play(window, cx))),
            )
            .child(div().child(times))
            .child(div().flex_1().text_color(theme.muted).child(kept))
            .child(
                ui::text_button("cancel", tr("取消", "Cancel"), Weight::Plain, cx).when(
                    !self.saving,
                    |button| {
                        button.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                    },
                ),
            )
            .child(
                ui::text_button("save", tr("保存剪辑", "Save"), Weight::Strong, cx)
                    .when(!can_save, |button| button.opacity(0.4))
                    .when(can_save, |button| {
                        button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.save(window, cx);
                        }))
                    }),
            );
        let card = ui::panel(cx)
            .p(px(PADDING))
            .flex()
            .flex_col()
            .gap(px(PADDING))
            .child(
                div()
                    .w(px(SCREEN.0))
                    .h(px(SCREEN.1))
                    .rounded(px(RADIUS))
                    .overflow_hidden()
                    .bg(rgba(0x000000ff))
                    .child(screen.size_full()),
            )
            .child(self.strip(cx))
            .child(row);
        let whole = div()
            .size_full()
            .p(px(float::MARGIN))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(card);
        motion::appear(whole, "in", 8.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearer_end_is_taken_and_else_the_place_in_between() {
        assert_eq!(nearest(1.1, (1., 9.), 0.3), Held::Start);
        assert_eq!(nearest(0.8, (1., 9.), 0.3), Held::Start);
        assert_eq!(nearest(9.2, (1., 9.), 0.3), Held::End);
        assert_eq!(nearest(5., (1., 9.), 0.3), Held::Head);
        // Both at one place: the one on the side of the mouse.
        assert_eq!(nearest(4.9, (5., 5.), 0.3), Held::Start);
        assert_eq!(nearest(5.1, (5., 5.), 0.3), Held::End);
    }

    #[test]
    fn times_have_tenths() {
        assert_eq!(exact(5.34), "0:05.3");
        assert_eq!(exact(59.97), "1:00.0");
    }
}

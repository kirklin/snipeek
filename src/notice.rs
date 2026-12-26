//! A line of text at the foot of the screen that goes away by itself.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window,
    div, prelude::*, px,
};
use snipeek_core::Rect;

use crate::app::Snipeek;
use crate::lang::tr;
use crate::{float, motion, touch, ui};

const HEIGHT: f32 = 64.;
const WIDTH: f32 = 460.;

struct Notice {
    text: SharedString,
    file: Option<PathBuf>,
    leaving: bool,
}

pub fn show(text: impl Into<SharedString>, cx: &mut App) {
    open(
        Notice {
            text: text.into(),
            file: None,
            leaving: false,
        },
        cx,
    );
}

/// Offers to show a file in the Finder as well.
pub fn show_file(text: impl Into<SharedString>, file: PathBuf, cx: &mut App) {
    open(
        Notice {
            text: text.into(),
            file: Some(file),
            leaving: false,
        },
        cx,
    );
}

fn open(notice: Notice, cx: &mut App) {
    if let Some(old) = Snipeek::update(cx, |snipeek| snipeek.notice.take()) {
        let _ = old.update(cx, |_, window, _| window.remove_window());
    }
    let free = float::free_space(touch::pointer());
    let frame = Rect::new(
        free.x + (free.width - WIDTH) / 2.,
        free.bottom() - HEIGHT - 24.,
        WIDTH,
        HEIGHT,
    );
    let linger = if notice.file.is_some() { 4000 } else { 2200 };
    let window = float::floating(frame, false, cx, |_, cx| cx.new(|_| notice));
    let Ok(window) = window else { return };
    Snipeek::update(cx, |snipeek| snipeek.notice = Some(window.into()));
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(linger))
            .await;
        let _ = window.update(cx, |notice, _, cx| {
            notice.leaving = true;
            cx.notify();
        });
        cx.background_executor().timer(motion::QUICK).await;
        let _ = window.update(cx, |_, window, _| window.remove_window());
    })
    .detach();
}

impl Render for Notice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let file = self.file.clone();
        let leaving = self.leaving;
        let height = if touch::is_roomy(window) { 50. } else { 40. };
        let line = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                ui::panel(cx)
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .pl(px(14.))
                    .pr(px(if file.is_some() { 6. } else { 14. }))
                    .h(px(height))
                    .child(self.text.clone())
                    .when_some(file, |row, file| {
                        let label = tr("在「访达」中显示", "Show in Finder");
                        row.child(
                            ui::text_button("reveal", label, ui::Weight::Plain, cx)
                                .on_click(move |_, _, cx| cx.reveal_path(&file)),
                        )
                    }),
            );
        if leaving {
            motion::vanish(line, "out")
        } else {
            motion::appear(line, "in", 8.)
        }
    }
}

//! A line of text at the foot of the screen that goes away by itself.

use std::path::PathBuf;
use std::rc::Rc;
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

/// What a button beside the text says and does.
#[derive(Clone)]
struct Offer {
    label: SharedString,
    accept: Rc<dyn Fn(&mut App)>,
}

struct Notice {
    text: SharedString,
    offer: Option<Offer>,
    leaving: bool,
}

pub fn show(text: impl Into<SharedString>, cx: &mut App) {
    open(text.into(), None, 2200, cx);
}

/// Offers to show a file in the Finder as well.
pub fn show_file(text: impl Into<SharedString>, file: PathBuf, cx: &mut App) {
    let label = tr("在「访达」中显示", "Show in Finder");
    offer(text, label, move |cx| cx.reveal_path(&file), cx);
}

/// Offers to do something as well.
pub fn offer(
    text: impl Into<SharedString>,
    label: impl Into<SharedString>,
    accept: impl Fn(&mut App) + 'static,
    cx: &mut App,
) {
    let (label, accept) = (label.into(), Rc::new(accept));
    open(text.into(), Some(Offer { label, accept }), 4000, cx);
}

/// Asks something that is asked only once, so there is more time to answer.
pub fn ask(
    text: impl Into<SharedString>,
    label: impl Into<SharedString>,
    accept: impl Fn(&mut App) + 'static,
    cx: &mut App,
) {
    let (label, accept) = (label.into(), Rc::new(accept));
    open(text.into(), Some(Offer { label, accept }), 15_000, cx);
}

/// `linger` is in thousandths of a second.
fn open(text: SharedString, offer: Option<Offer>, linger: u64, cx: &mut App) {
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
    let notice = Notice {
        text,
        offer,
        leaving: false,
    };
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
        let offer = self.offer.clone();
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
                    .pr(px(if offer.is_some() { 6. } else { 14. }))
                    .h(px(height))
                    .child(self.text.clone())
                    .when_some(offer, |row, Offer { label, accept }| {
                        row.child(
                            ui::text_button("offer", label, ui::Weight::Plain, cx)
                                .on_click(move |_, _, cx| accept(cx)),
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

//! The seconds before a delayed capture.

use std::time::Duration;

use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Task, Window,
    WindowHandle, div, prelude::*, px,
};
use snipeek_core::Rect;

use crate::app::Snipeek;
use crate::lang::tr;
use crate::theme::Theme;
use crate::{float, motion, output, touch, ui};

const SIZE: (f32, f32) = (240., 80.);
/// How long it takes until the screen no longer shows a window that was closed.
const CLEARING: Duration = Duration::from_millis(120);

/// A capture that is about to be made. Dropping it keeps that from happening.
pub struct Countdown {
    window: WindowHandle<Clock>,
    _running: Task<()>,
}

struct Clock {
    left: u32,
}

/// Counts down where the mouse is and then does what is to be done.
pub fn start(seconds: u32, then: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let free = float::free_space(touch::pointer());
    let frame = Rect::new(
        free.x + (free.width - SIZE.0) / 2.,
        free.bottom() - SIZE.1 - 24.,
        SIZE.0,
        SIZE.1,
    );
    let opened = float::floating(frame, false, cx, |_, cx| {
        cx.new(|_| Clock { left: seconds })
    });
    let window = match opened {
        Ok(window) => window,
        Err(error) => {
            return output::failed(tr("未能开始倒计时", "Couldn’t start the timer"), &error, cx);
        }
    };
    let running = cx.spawn(async move |cx| {
        for left in (1..=seconds).rev() {
            let _ = window.update(cx, |clock, _, cx| {
                clock.left = left;
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(1)).await;
        }
        let _ = window.update(cx, |_, window, _| window.remove_window());
        cx.background_executor().timer(CLEARING).await;
        cx.update(|cx| {
            // The task must not end itself before it is done.
            let own = Snipeek::update(cx, |snipeek| snipeek.countdown.take());
            then(cx);
            cx.defer(move |_| drop(own));
        });
    });
    let countdown = Countdown {
        window,
        _running: running,
    };
    Snipeek::update(cx, |snipeek| snipeek.countdown = Some(countdown));
}

/// Calls off what was to come, and says whether there was anything.
pub fn cancel(cx: &mut App) -> bool {
    let Some(countdown) = Snipeek::update(cx, |snipeek| snipeek.countdown.take()) else {
        return false;
    };
    let window = countdown.window;
    drop(countdown);
    let _ = window.update(cx, |_, window, _| window.remove_window());
    true
}

impl Render for Clock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let muted = Theme::get(cx).muted;
        let card = ui::panel(cx)
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            .pr(px(6.))
            .h(px(if touch::is_roomy(window) { 52. } else { 44. }))
            .child(
                div()
                    .min_w(px(20.))
                    .text_center()
                    .text_size(px(22.))
                    .line_height(px(26.))
                    .child(self.left.to_string()),
            )
            .child(
                div()
                    .text_color(muted)
                    .child(tr("秒后截图", "seconds to go")),
            )
            .child(
                ui::text_button("cancel", tr("取消", "Cancel"), ui::Weight::Plain, cx).on_click(
                    |_, _, cx| {
                        cx.defer(|cx| {
                            cancel(cx);
                        });
                    },
                ),
            );
        let whole = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(card);
        motion::appear(whole, "in", 8.)
    }
}

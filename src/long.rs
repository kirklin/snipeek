//! Capturing a page longer than the screen.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, AppContext, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, ParentElement,
    Point, Render, Styled, Task, Window, WindowHandle, canvas, div, prelude::*, px,
};
use snipeek_core::stitch::{Joined, Stitcher};
use snipeek_core::{Bitmap, Rect};
use snipeek_platform::capture::AreaCapture;
use snipeek_platform::{elements, input, panel};

use crate::float::{self, Border};
use crate::lang::{control_permission, tr};
use crate::output::{self, Product};
use crate::surface::Surface;
use crate::theme::Theme;
use crate::ui::{self, IconButton, IconName, Weight, divider};
use crate::{notice, overlay, pin, touch};

type At = snipeek_core::Point;

/// A picture longer than this many bytes would not fit into memory next to its copies.
const LONGEST: usize = 320_000_000;
const PREVIEW: (u32, u32) = (120, 320);
const PANEL: (f32, f32) = (480., 72.);

#[derive(Clone, Copy, PartialEq)]
enum State {
    Following,
    /// The page has moved too far between two pictures.
    Lost,
    /// The end of the page, or of what fits into one picture.
    Ended,
}

pub struct LongCapture {
    focus: FocusHandle,
    stitcher: Arc<Mutex<Option<Stitcher>>>,
    /// The page so far and its size in the pixels of the screen.
    preview: Option<Surface>,
    size: (u32, u32),
    scale: f32,
    state: State,
    automatic: bool,
    border: WindowHandle<Border>,
    preview_window: Option<WindowHandle<Preview>>,
    /// The windows of this capture, which must not get into it.
    own_windows: Vec<u32>,
    _watching: Task<()>,
}

struct Preview {
    of: gpui::Entity<LongCapture>,
    _changes: gpui::Subscription,
}

enum Use {
    Copy,
    Save,
    Pin,
}

/// `area` is in points from the top left of its display, which is at `frame`.
pub fn start(display: u32, area: Rect, frame: Rect, cx: &mut App) {
    let on_desktop = area.translate(frame.x, frame.y);
    let opened = float::border(on_desktop, cx).and_then(|border| {
        let place = float::beside(&on_desktop, PANEL.0, PANEL.1);
        let window = float::floating(place, false, cx, |window, cx| {
            let view = cx.new(|cx| LongCapture::new(display, area, frame, border, window, cx));
            window.focus(&view.focus_handle(cx), cx);
            view
        })?;
        let view = window.entity(cx)?;
        // Beside the area, on whichever side there is room.
        let (width, height) = (PREVIEW.0 as f32 + 12., PREVIEW.1 as f32 + 12.);
        let free = float::free_space(At::new(on_desktop.x, on_desktop.y));
        let x = if on_desktop.right() + 12. + width <= free.right() {
            on_desktop.right() + 12.
        } else {
            (on_desktop.x - 12. - width).max(free.x)
        };
        let y = on_desktop.y.min(free.bottom() - height).max(free.y);
        let preview = float::floating(Rect::new(x, y, width, height), false, cx, |_, cx| {
            cx.new(|cx| Preview {
                _changes: cx.observe(&view, |_, _, cx| cx.notify()),
                of: view,
            })
        })?;
        let own = [
            border.update(cx, |_, window, _| panel::window_id(window))?,
            preview.update(cx, |_, window, _| panel::window_id(window))?,
            window.update(cx, |_, window, _| panel::window_id(window))?,
        ];
        window.update(cx, |view, _, _| {
            view.preview_window = Some(preview);
            view.own_windows = own.into_iter().flatten().collect();
        })
    });
    if let Err(error) = opened {
        output::failed(
            tr("未能开始长截图", "Couldn’t start the long capture"),
            &error,
            cx,
        );
    }
}

impl Focusable for LongCapture {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl LongCapture {
    fn new(
        display: u32,
        area: Rect,
        frame: Rect,
        border: WindowHandle<Border>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stitcher = Arc::new(Mutex::new(None));
        let shared = stitcher.clone();
        let watching = cx.spawn_in(window, async move |this, cx| {
            // The windows of this capture must be on the screen to be left out of it.
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let watched = Self::watch(&this, cx, display, area, frame, shared).await;
            if let Err(error) = watched {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.close(window, cx);
                    let what = tr("长截图已中断", "The long capture stopped");
                    cx.defer(move |cx| output::failed(what, &error, cx));
                });
            }
        });
        Self {
            focus: cx.focus_handle(),
            stitcher,
            preview: None,
            size: (0, 0),
            scale: 1.,
            state: State::Following,
            automatic: elements::has_permission(),
            border,
            preview_window: None,
            own_windows: Vec::new(),
            _watching: watching,
        }
    }

    /// Takes picture after picture of the area and joins them until the window closes.
    async fn watch(
        this: &gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncWindowContext,
        display: u32,
        area: Rect,
        frame: Rect,
        shared: Arc<Mutex<Option<Stitcher>>>,
    ) -> anyhow::Result<()> {
        let own = this.read_with(cx, |this, _| this.own_windows.clone())?;
        let camera = cx
            .background_spawn(async move { AreaCapture::new(display, area, &own) })
            .await?;
        let camera = Arc::new(Mutex::new(camera));
        let middle = At::new(
            frame.x + area.x + area.width / 2.,
            frame.y + area.y + area.height / 2.,
        );
        let step = (area.height * 0.4).clamp(20., 400.) as i32;
        let mut still = 0;
        loop {
            let Ok((automatic, state)) = this.read_with(cx, |this, _| (this.automatic, this.state))
            else {
                return Ok(());
            };
            if state == State::Ended {
                return Ok(());
            }
            let first = shared.lock().unwrap().is_none();
            if automatic && !first {
                input::scroll(
                    middle,
                    if state == State::Lost {
                        -step / 2
                    } else {
                        step
                    },
                );
            }
            let pause = if automatic { 260 } else { 80 };
            cx.background_executor()
                .timer(Duration::from_millis(pause))
                .await;
            let (camera, stitcher) = (camera.clone(), shared.clone());
            let joined = cx.background_spawn(async move {
                let picture = camera.lock().unwrap().take()?;
                let mut stitcher = stitcher.lock().unwrap();
                let joined = match stitcher.as_mut() {
                    Some(stitcher) => stitcher.push(&picture)?,
                    None => {
                        *stitcher = Some(Stitcher::new(picture.clone()));
                        Joined::Added(picture.height as usize)
                    }
                };
                let page = stitcher.as_ref().unwrap();
                let preview = match joined {
                    Joined::Added(_) => Some(page.preview(PREVIEW.0 * 2, PREVIEW.1 * 2)?),
                    _ => None,
                };
                let size = (picture.width, page.height() as u32);
                anyhow::Ok((joined, preview, size, picture.scale))
            });
            let (joined, preview, size, scale) = joined.await?;
            still = if joined == Joined::Nothing {
                still + 1
            } else {
                0
            };
            let shown = this.update_in(cx, |this, window, cx| {
                let full = size.0 as usize * size.1 as usize * 4 > LONGEST;
                let state = match joined {
                    // A page that no longer moves has come to its end.
                    _ if full || (automatic && still >= 4) => State::Ended,
                    Joined::Lost => State::Lost,
                    _ => State::Following,
                };
                (this.size, this.scale) = (size, scale);
                if let Some(preview) = preview {
                    this.show_preview(&preview, window, cx);
                }
                if state != this.state || joined != Joined::Nothing {
                    this.state = state;
                    cx.notify();
                }
            });
            if shown.is_err() {
                return Ok(());
            }
        }
    }

    fn show_preview(&mut self, preview: &Bitmap, _: &mut Window, cx: &mut Context<Self>) {
        let old = self.preview.replace(Surface::new(preview));
        if let (Some(old), Some(window)) = (old, self.preview_window) {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| old.release(window, cx));
            });
        }
    }

    fn toggle_automatic(&mut self, cx: &mut Context<Self>) {
        if !self.automatic && !elements::has_permission() {
            elements::request_permission();
            let name = control_permission();
            let text = tr(
                format!("「{name}」权限未开启，开启后可以自动滚动。你也可以自己滚动。"),
                format!("Allow {name} to scroll automatically, or scroll by yourself."),
            );
            cx.defer(move |cx| notice::show(text, cx));
            return;
        }
        self.automatic = !self.automatic;
        cx.notify();
    }

    fn finish(&mut self, what: Use, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stitcher) = self.stitcher.lock().unwrap().take() else {
            return;
        };
        self.close(window, cx);
        cx.spawn(async move |_, cx| {
            let image = cx.background_spawn(async move { stitcher.finish() }).await;
            cx.update(|cx| {
                let image = match image {
                    Ok(image) => image,
                    Err(error) => {
                        let what = tr("未能完成长截图", "Couldn’t finish the long capture");
                        return output::failed(what, &error, cx);
                    }
                };
                let product = Product {
                    image,
                    marks: Vec::new(),
                    app: tr("长截图", "Long capture").into(),
                    title: String::new(),
                    screen: None,
                    on_backdrop: false,
                    is_kept: false,
                };
                match what {
                    Use::Copy => {
                        output::copy(product, cx);
                    }
                    Use::Save => output::save(product, cx),
                    Use::Pin => {
                        pin::open_at_mouse(product.image.clone(), Vec::new(), cx);
                        output::keep(product, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (border, preview) = (self.border, self.preview_window.take());
        window.remove_window();
        cx.defer(move |cx| {
            let _ = border.update(cx, |_, window, _| window.remove_window());
            if let Some(preview) = preview {
                let _ = preview.update(cx, |_, window, _| window.remove_window());
            }
        });
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        match key.key.as_str() {
            "escape" => self.close(window, cx),
            "enter" => self.finish(Use::Copy, window, cx),
            "c" if key.modifiers.platform => self.finish(Use::Copy, window, cx),
            "s" if key.modifiers.platform => self.finish(Use::Save, window, cx),
            _ => {}
        }
    }
}

impl Render for LongCapture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let theme = Theme::get(cx);
        let status = match self.state {
            State::Lost if !self.automatic => tr(
                "滚动过快，请往回滚动一点。",
                "Too fast. Scroll back a little.",
            )
            .to_owned(),
            _ if self.size.1 == 0 => tr("请滚动页面", "Scroll the page").into(),
            _ => overlay::size_label(self.size.0 as f32, self.size.1 as f32, self.scale, cx),
        };
        let button = |id: &'static str, icon, hint: &'static str, keys: &'static str| {
            IconButton::new(id, icon, hint)
                .keys(keys)
                .disabled(self.size.1 == 0)
        };
        let automatic = self.automatic && self.state != State::Ended;
        div()
            .size_full()
            .px(px(float::MARGIN))
            .flex()
            .items_center()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(
                ui::panel(cx)
                    .p(px(3.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .px(px(8.))
                            .min_w(px(96.))
                            .text_color(if self.state == State::Lost {
                                theme.danger
                            } else {
                                theme.text
                            })
                            .child(status),
                    )
                    .child(divider(cx))
                    .child(
                        IconButton::new(
                            "automatic",
                            if automatic {
                                IconName::Pause
                            } else {
                                IconName::ChevronsDown
                            },
                            if automatic {
                                tr("停止自动滚动", "Stop scrolling")
                            } else {
                                tr("自动滚动", "Scroll automatically")
                            },
                        )
                        .disabled(self.state == State::Ended)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_automatic(cx))),
                    )
                    .child(divider(cx))
                    .child(
                        IconButton::new("close", IconName::X, tr("取消", "Cancel"))
                            .keys("Esc")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        button("pin", IconName::Pin, tr("贴图", "Pin"), "").on_click(
                            cx.listener(|this, _, window, cx| this.finish(Use::Pin, window, cx)),
                        ),
                    )
                    .child(
                        button("save", IconName::Download, tr("保存", "Save"), "⌘S").on_click(
                            cx.listener(|this, _, window, cx| this.finish(Use::Save, window, cx)),
                        ),
                    )
                    .child(
                        ui::text_button("copy", tr("复制", "Copy"), Weight::Strong, cx).on_click(
                            cx.listener(|this, _, window, cx| this.finish(Use::Copy, window, cx)),
                        ),
                    ),
            )
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let page = self.of.read(cx);
        let Some(surface) = page.preview.clone() else {
            return div();
        };
        let (width, height) = surface.size();
        let (width, height) = (width / 2., height / 2.);
        let painting = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                surface.paint(Point::new(bounds.left(), bounds.top()), 0.5, window);
            },
        );
        div().size_full().child(
            ui::panel(cx)
                .w(px(width + 2.))
                .overflow_hidden()
                .child(painting.w(px(width)).h(px(height))),
        )
    }
}

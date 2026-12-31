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
use snipeek_platform::windows::{self, WindowInfo};
use snipeek_platform::{elements, input, panel};

use crate::app::Snipeek;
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
const PANEL: (f32, f32) = (540., 72.);
/// So many times in a row the page may stay where it is before it counts as not moving.
const PATIENCE: u32 = 4;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Following,
    /// The page has moved too far between two pictures.
    Lost,
    /// The end of the page, or of what fits into one picture.
    Ended,
}

/// How the page is scrolled for the user.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Turn {
    /// With the wheel of the mouse, which is on the page. Works everywhere.
    Wheel,
    /// By sending the wheel to the window, so that the mouse can be elsewhere.
    Window,
}

/// Whether the app of the page takes what is sent to its window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Reach {
    #[default]
    Unknown,
    Works,
    Fails,
}

/// Decides when and how the page is scrolled.
#[derive(Default)]
struct Pace {
    /// The user scrolls.
    by_hand: bool,
    /// The user has stopped the scrolling.
    paused: bool,
    reach: Reach,
    /// How many times in a row the page was scrolled through its window.
    sent: u32,
    /// How many times in a row it did not move although it was scrolled.
    still: u32,
}

/// The window with the page, and those that were over it from the start.
struct Page {
    window: WindowInfo,
    above: Vec<u32>,
}

pub struct LongCapture {
    focus: FocusHandle,
    stitcher: Arc<Mutex<Option<Stitcher>>>,
    /// The page so far and its size in the pixels of the screen.
    preview: Option<Surface>,
    size: (u32, u32),
    scale: f32,
    state: State,
    pace: Pace,
    /// Whether scrolling waits, for the mouse or for the page to be uncovered.
    waiting: bool,
    /// Whether anything was added to the first picture.
    has_grown: bool,
    /// The area on the desktop, and the windows with the controls and the preview, which may lie
    /// over it.
    area: Rect,
    controls: [Rect; 2],
    page: Option<Page>,
    /// Where on the page the mouse was last. What is scrolled is there.
    at: At,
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
        let aside = Rect::new(x, y, width, height);
        let preview = float::floating(aside, false, cx, |_, cx| {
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
        window.update(cx, |view, window, _| {
            view.preview_window = Some(preview);
            view.own_windows = own.into_iter().flatten().collect();
            view.controls = [place, aside];
            if !view.pace.by_hand {
                view.put_mouse_on_page();
            }
            // Without the keyboard, the keys for stopping would do nothing before a click.
            let _ = panel::make_key(window);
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
            let watched = Self::watch(&this, cx, display, area, shared).await;
            if let Err(error) = watched {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.close(window, cx);
                    let what = tr("长截图已中断", "The long capture stopped");
                    cx.defer(move |cx| output::failed(what, &error, cx));
                });
            }
        });
        let on_desktop = area.translate(frame.x, frame.y);
        Self {
            focus: cx.focus_handle(),
            stitcher,
            preview: None,
            size: (0, 0),
            scale: 1.,
            state: State::Following,
            pace: Pace {
                by_hand: !Snipeek::get(cx).settings.long_scrolls || !input::can_scroll(),
                ..Pace::default()
            },
            waiting: false,
            has_grown: false,
            area: on_desktop,
            controls: [Rect::default(); 2],
            page: None,
            at: middle(&on_desktop),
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
        shared: Arc<Mutex<Option<Stitcher>>>,
    ) -> anyhow::Result<()> {
        let own = this.read_with(cx, |this, _| this.own_windows.clone())?;
        let camera = cx
            .background_spawn(async move { AreaCapture::new(display, area, &own) })
            .await?;
        let camera = Arc::new(Mutex::new(camera));
        let step = (area.height * 0.4).clamp(20., 400.) as i32;
        let mut is_moving = false;
        loop {
            let is_first = shared.lock().unwrap().is_none();
            // Asked right before each step, so that the page stops as soon as the user says so.
            let turned = this.update(cx, |this, cx| {
                (this.state != State::Ended).then(|| {
                    let turn = this.next_turn(cx).filter(|_| !is_first);
                    this.scroll(turn, step);
                    turn
                })
            });
            let Ok(turned) = turned else {
                return Ok(());
            };
            let pause = match turned {
                Some(Some(_)) => 260,
                // A page scrolled by hand can be fast.
                _ if is_moving => 10,
                _ => 80,
            };
            cx.background_executor()
                .timer(Duration::from_millis(pause))
                .await;
            let Some(turn) = turned else {
                is_moving = false;
                continue;
            };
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
            is_moving = joined != Joined::Nothing;
            let shown = this.update_in(cx, |this, window, cx| {
                let is_full = size.0 as usize * size.1 as usize * 4 > LONGEST;
                let is_at_end = this.pace.learn(turn, joined);
                // What the user chose while the picture was taken holds.
                let is_at_end = is_at_end && !this.pace.by_hand;
                let state = match joined {
                    _ if is_full || is_at_end => State::Ended,
                    Joined::Lost => State::Lost,
                    _ => State::Following,
                };
                this.has_grown |= !is_first && matches!(joined, Joined::Added(_));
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

    /// How the page is to be scrolled now, if at all.
    fn next_turn(&mut self, cx: &mut Context<Self>) -> Option<Turn> {
        let mouse = input::mouse();
        let is_on_page = is_on_page(mouse, &self.area, &self.controls);
        if is_on_page {
            self.at = mouse;
        }
        let turn = if self.pace.is_running() && self.find_page() {
            self.pace.next(is_on_page)
        } else {
            None
        };
        let waiting = self.pace.is_running() && turn.is_none();
        if waiting != self.waiting {
            self.waiting = waiting;
            cx.notify();
        }
        turn
    }

    /// Looks for the window with the page, and whether it can be seen as at the start. What covers
    /// it would get into the picture.
    fn find_page(&mut self) -> bool {
        let list: Vec<WindowInfo> = windows::on_screen()
            .into_iter()
            .filter(|window| !self.own_windows.contains(&window.id))
            .collect();
        match &mut self.page {
            Some(page) => page.is_in_sight(&list, &self.area),
            page => {
                *page = Page::find(&list, &self.area, self.at);
                true
            }
        }
    }

    fn scroll(&self, turn: Option<Turn>, step: i32) {
        let points = match self.state {
            State::Lost => -step / 2,
            _ => step,
        };
        match (turn, &self.page) {
            (Some(Turn::Wheel), _) => input::scroll(points),
            (Some(Turn::Window), Some(page)) => input::scroll_window(&page.window, self.at, points),
            _ => {}
        }
    }

    fn put_mouse_on_page(&self) {
        if !is_on_page(input::mouse(), &self.area, &self.controls) {
            input::move_mouse(self.at);
        }
    }

    /// Lets the user scroll, or scrolls for them, from now on and in the captures to come.
    fn scroll_by_hand(&mut self, by_hand: bool, cx: &mut Context<Self>) {
        if !by_hand && !input::can_scroll() {
            elements::request_permission();
            let name = control_permission();
            let text = tr(
                format!("「{name}」权限未开启，开启后可以自动滚动。你也可以自己滚动。"),
                format!("Allow {name} to scroll automatically, or scroll by yourself."),
            );
            cx.defer(move |cx| notice::show(text, cx));
            return;
        }
        Snipeek::update_settings(cx, |settings| settings.long_scrolls = !by_hand);
        self.pace.by_hand = by_hand;
        self.go_on(cx);
    }

    /// Stops the scrolling or goes on with it, also at what seemed to be the end.
    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if self.pace.by_hand {
            return;
        }
        if self.pace.paused || self.state == State::Ended {
            self.go_on(cx);
        } else {
            self.pace.paused = true;
            self.waiting = false;
            cx.notify();
        }
    }

    fn go_on(&mut self, cx: &mut Context<Self>) {
        (self.pace.paused, self.pace.still, self.waiting) = (false, 0, false);
        if self.state == State::Ended {
            self.state = State::Following;
        }
        if self.pace.is_running() && self.pace.reach == Reach::Fails {
            self.put_mouse_on_page();
        }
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
            "space" if !event.is_held => self.toggle_pause(cx),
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
            State::Lost if !self.pace.is_running() => tr(
                "滚动过快，请往回滚动一点。",
                "Too fast. Scroll back a little.",
            )
            .to_owned(),
            // Short, so that the buttons stay where they are while the mouse is on its way to them.
            State::Following | State::Lost if self.waiting || self.pace.paused => {
                tr("已暂停", "Paused").into()
            }
            _ if self.pace.by_hand && !self.has_grown => tr("请滚动页面", "Scroll the page").into(),
            _ if self.size.1 == 0 => String::new(),
            _ => overlay::size_label(self.size.0 as f32, self.size.1 as f32, self.scale, cx),
        };
        let button = |id: &'static str, icon, hint: &'static str, keys: &'static str| {
            IconButton::new(id, icon, hint)
                .keys(keys)
                .disabled(self.size.1 == 0)
        };
        let is_running = self.pace.is_running() && self.state != State::Ended;
        let this = cx.entity().downgrade();
        let ways = ui::segments(
            "way",
            [
                (
                    false,
                    IconName::ChevronsDown,
                    tr("自动滚动", "Scroll automatically").into(),
                ),
                (
                    true,
                    IconName::Hand,
                    tr("手动滚动", "Scroll by yourself").into(),
                ),
            ],
            self.pace.by_hand,
            move |by_hand, _, cx| {
                let _ = this.update(cx, |this, cx| this.scroll_by_hand(by_hand, cx));
            },
            cx,
        );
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
                    .child(ways)
                    .child(
                        IconButton::new(
                            "pause",
                            if is_running {
                                IconName::Pause
                            } else {
                                IconName::Play
                            },
                            if is_running {
                                tr("暂停", "Pause")
                            } else {
                                tr("继续", "Resume")
                            },
                        )
                        .keys(tr("空格", "Space"))
                        .disabled(self.pace.by_hand)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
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

impl Pace {
    fn is_running(&self) -> bool {
        !self.by_hand && !self.paused
    }

    fn next(&self, is_mouse_on_page: bool) -> Option<Turn> {
        match self.reach {
            _ if !self.is_running() => None,
            _ if is_mouse_on_page => Some(Turn::Wheel),
            Reach::Fails => None,
            _ => Some(Turn::Window),
        }
    }

    /// Learns from what a turn did, and whether the page has come to its end.
    fn learn(&mut self, turn: Option<Turn>, joined: Joined) -> bool {
        self.still = match (turn, joined) {
            (Some(_), Joined::Nothing) => self.still + 1,
            _ => 0,
        };
        self.sent = match turn {
            Some(Turn::Window) => self.sent + 1,
            _ => 0,
        };
        if self.sent > 0 && self.reach == Reach::Unknown {
            // Pages glide on for a moment after the wheel was turned, which proves nothing.
            if self.sent > 2 && matches!(joined, Joined::Added(_)) {
                self.reach = Reach::Works;
            } else if self.still >= PATIENCE {
                (self.reach, self.still) = (Reach::Fails, 0);
            }
        }
        self.still >= PATIENCE
    }
}

impl Page {
    /// Finds the window at a point. `list` begins with the frontmost.
    fn find(list: &[WindowInfo], area: &Rect, at: At) -> Option<Self> {
        let index = list
            .iter()
            .position(|window| is_ordinary(window) && window.frame.contains(at))?;
        let above = list[..index].iter().filter(|over| covers(over, area));
        Some(Self {
            above: above.map(|over| over.id).collect(),
            window: list[index].clone(),
        })
    }

    /// Whether the window is there and nothing new of other apps covers its page.
    fn is_in_sight(&mut self, list: &[WindowInfo], area: &Rect) -> bool {
        let Some(index) = list.iter().position(|window| window.id == self.window.id) else {
            return false;
        };
        self.window = list[index].clone();
        !list[..index].iter().any(|over| {
            covers(over, area) && over.pid != self.window.pid && !self.above.contains(&over.id)
        })
    }
}

/// Whether a window belongs to the work of the user, not to the Dock, menus or messages.
fn is_ordinary(window: &WindowInfo) -> bool {
    (0..20).contains(&window.layer)
}

fn covers(window: &WindowInfo, area: &Rect) -> bool {
    is_ordinary(window) && !window.frame.intersect(area).is_empty()
}

fn middle(area: &Rect) -> At {
    At::new(area.x + area.width / 2., area.y + area.height / 2.)
}

/// Whether the mouse is on the page and not on one of the windows that may lie over it.
fn is_on_page(mouse: At, page: &Rect, controls: &[Rect]) -> bool {
    page.contains(mouse) && !controls.iter().any(|control| control.contains(mouse))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_waits_while_the_mouse_is_elsewhere() {
        let page = Rect::new(100., 100., 600., 500.);
        let below = [Rect::new(86., 600., 508., 72.), Rect::default()];
        assert!(is_on_page(At::new(400., 350.), &page, &below));
        assert!(!is_on_page(At::new(400., 630.), &page, &below));
        assert!(!is_on_page(At::new(720., 350.), &page, &below));
        // An area as large as the display has the controls inside.
        let inside = [Rect::new(86., 500., 508., 72.), Rect::default()];
        assert!(is_on_page(At::new(400., 350.), &page, &inside));
        assert!(!is_on_page(At::new(400., 530.), &page, &inside));
    }

    const ADDED: Joined = Joined::Added(9);

    #[test]
    fn the_page_scrolls_on_when_the_mouse_leaves() {
        let mut pace = Pace::default();
        assert_eq!(pace.next(true), Some(Turn::Wheel));
        assert!(!pace.learn(Some(Turn::Wheel), ADDED));
        for _ in 0..3 {
            assert_eq!(pace.next(false), Some(Turn::Window));
            assert!(!pace.learn(Some(Turn::Window), ADDED));
        }
        assert_eq!(pace.reach, Reach::Works);
        let ends: Vec<bool> = (0..4)
            .map(|_| pace.learn(Some(Turn::Window), Joined::Nothing))
            .collect();
        assert_eq!(ends, [false, false, false, true]);
    }

    #[test]
    fn a_page_that_only_follows_the_mouse_waits_for_it() {
        let mut pace = Pace::default();
        // It glides on for a moment after the mouse has left.
        for joined in [ADDED, ADDED].into_iter().chain([Joined::Nothing; 4]) {
            assert_eq!(pace.next(false), Some(Turn::Window));
            assert!(!pace.learn(Some(Turn::Window), joined));
        }
        assert_eq!((pace.reach, pace.next(false)), (Reach::Fails, None));
        assert!(!pace.learn(None, Joined::Nothing));
        assert_eq!(pace.next(true), Some(Turn::Wheel));
        let ends = (0..4).filter(|_| pace.learn(Some(Turn::Wheel), Joined::Nothing));
        assert_eq!(ends.count(), 1);
    }

    #[test]
    fn nothing_scrolls_by_hand_or_while_paused() {
        for (by_hand, paused) in [(true, false), (false, true)] {
            let mut pace = Pace {
                by_hand,
                paused,
                ..Pace::default()
            };
            assert_eq!((pace.next(true), pace.next(false)), (None, None));
            assert!(!(0..9).any(|_| pace.learn(None, Joined::Nothing)));
        }
    }

    #[test]
    fn a_page_that_gets_covered_waits() {
        let window = |id, pid, layer, x: f32| WindowInfo {
            id,
            pid,
            app: String::new(),
            title: String::new(),
            layer,
            frame: Rect::new(x, 0., 500., 500.),
        };
        let area = Rect::new(100., 100., 300., 300.);
        // A menu bar, a small window that was there before, and the page.
        let (menu, small, page) = (
            window(1, 1, 25, 0.),
            window(2, 2, 3, 390.),
            window(3, 3, 0, 0.),
        );
        let start = [menu.clone(), small.clone(), page.clone()];
        let mut found = Page::find(&start, &area, middle(&area)).unwrap();
        assert_eq!((found.window.id, &found.above), (3, &vec![2]));
        assert!(found.is_in_sight(&start, &area));
        // A list that opens in the app itself, and a window beside the area.
        let (own, beside) = (window(4, 3, 0, 0.), window(5, 5, 0, 600.));
        assert!(found.is_in_sight(&[beside, own, page.clone()], &area));
        assert!(!found.is_in_sight(&[window(6, 6, 0, 0.), page], &area));
        assert!(!found.is_in_sight(&[menu, small], &area));
    }
}

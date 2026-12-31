//! The small picture that shows up in the corner after a capture and can be dragged away.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui::{
    App, AppContext, ClickEvent, Context, ExternalDragPayload, FileDragPaths, IntoElement,
    ParentElement, Render, Styled, Task, Window, WindowHandle, canvas, div, prelude::*, px, rgba,
};
use snipeek_core::{Bitmap, Rect};

use crate::app::Snipeek;
use crate::lang::tr;
use crate::output::{self, Product};
use crate::surface::Surface;
use crate::theme::{RADIUS, Theme};
use crate::ui::{IconName, icon};
use crate::{float, motion, pin, touch, ui};

/// The largest and the smallest the picture gets, in points.
const MOST: (f32, f32) = (220., 150.);
const LEAST: (f32, f32) = (150., 72.);
const PADDING: f32 = 5.;
/// The space between it and the edges of the display.
const EDGE: f32 = 18.;
const LINGER: Duration = Duration::from_secs(6);
const STEP: Duration = Duration::from_millis(200);
const DAY: Duration = Duration::from_secs(24 * 3600);

pub struct Thumbnail {
    product: Product,
    /// What another app gets, and whether it is one that stays.
    file: PathBuf,
    is_saved: bool,
    /// Whether the file shows light above white.
    has_light: bool,
    picture: Surface,
    /// Where in the card the picture is drawn, and how large.
    room: (f32, f32),
    size: (f32, f32),
    frame: Rect,
    dragged: bool,
    leaving: bool,
    /// What the button does that the mouse is over. A hint would lie over the next one.
    hint: Option<&'static str>,
    _waiting: Option<Task<()>>,
}

/// What is under the mouse while the picture is dragged.
pub struct Dragged {
    pub picture: Surface,
    pub size: (f32, f32),
}

/// Shows a capture that was copied or, when there is a `file` of it, saved.
pub fn show(product: Product, image: Bitmap, file: Option<PathBuf>, cx: &mut App) {
    let settings = Snipeek::get(cx).settings.clone();
    let place = float::free_space(touch::pointer());
    let has_light = settings.hdr && image.glow.is_some();
    cx.spawn(async move |cx| {
        let work = product.clone();
        let made = cx
            .background_spawn(async move {
                let is_saved = file.is_some();
                let file = match file {
                    Some(file) => file,
                    None => output::write(&work, &image, &folder(), &settings)?,
                };
                let size = fitted((image.width as f32, image.height as f32), image.scale);
                let small = image.resize((size.0 * 2.) as u32, (size.1 * 2.) as u32)?;
                anyhow::Ok((file, is_saved, small, size))
            })
            .await;
        cx.update(|cx| match made {
            Ok((file, is_saved, small, size)) => {
                open(product, file, is_saved, has_light, &small, size, place, cx)
            }
            Err(error) => eprintln!("the picture of the capture does not show: {error:#}"),
        });
    })
    .detach();
}

/// Where files are that were only made to be dragged.
pub fn folder() -> PathBuf {
    std::env::temp_dir().join("com.snipeek.captures")
}

/// Removes files of earlier days that were made to be dragged.
pub fn clean_up() {
    if let Err(error) = remove_old(&folder(), SystemTime::now()) {
        eprintln!("old captures stay in the temporary folder: {error}");
    }
}

fn remove_old(folder: &Path, now: SystemTime) -> std::io::Result<()> {
    if !folder.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(folder)?.flatten() {
        let changed = entry.metadata()?.modified()?;
        if now.duration_since(changed).is_ok_and(|age| age > DAY) {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// The size in points at which a picture is shown whole.
pub fn fitted((width, height): (f32, f32), scale: f32) -> (f32, f32) {
    let zoom = (MOST.0 / width).min(MOST.1 / height).min(1. / scale);
    ((width * zoom).max(1.), (height * zoom).max(1.))
}

fn open(
    product: Product,
    file: PathBuf,
    is_saved: bool,
    has_light: bool,
    small: &Bitmap,
    size: (f32, f32),
    place: Rect,
    cx: &mut App,
) {
    close(cx);
    let room = (size.0.max(LEAST.0), size.1.max(LEAST.1));
    let (width, height) = (
        room.0 + PADDING * 2. + 2. + float::MARGIN * 2.,
        room.1 + PADDING * 2. + 2. + float::MARGIN * 2.,
    );
    let frame = Rect::new(
        place.right() - width - EDGE + float::MARGIN,
        place.bottom() - height - EDGE + float::MARGIN,
        width,
        height,
    );
    let picture = Surface::new(small);
    let window = float::floating(frame, false, cx, |window, cx| {
        cx.new(|cx| {
            let mut thumbnail = Thumbnail {
                product,
                file,
                is_saved,
                has_light,
                picture,
                room,
                size,
                frame,
                dragged: false,
                leaving: false,
                hint: None,
                _waiting: None,
            };
            thumbnail.wait(window, cx);
            thumbnail
        })
    });
    match window {
        Ok(window) => Snipeek::update(cx, |snipeek| snipeek.thumbnail = Some(window)),
        Err(error) => eprintln!("the picture of the capture does not show: {error:#}"),
    }
}

/// Takes away the one that is open.
pub fn close(cx: &mut App) {
    if let Some(window) = Snipeek::update(cx, |snipeek| snipeek.thumbnail.take()) {
        remove(window, cx);
    }
}

fn remove(window: WindowHandle<Thumbnail>, cx: &mut App) {
    let _ = window.update(cx, |this, window, cx| {
        this.picture.release(window, cx);
        window.remove_window();
    });
}

impl Thumbnail {
    /// Leaves after a while in which nobody was at it.
    fn wait(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._waiting = Some(cx.spawn_in(window, async move |this, cx| {
            let mut left = LINGER;
            while !left.is_zero() {
                cx.background_executor().timer(STEP).await;
                let busy = this.update_in(cx, |this, window, cx| {
                    if cx.has_active_drag() {
                        return Some(true);
                    }
                    let is_over = this.frame.contains(touch::pointer());
                    // It was let go somewhere else, so it has done its work.
                    let done = this.dragged && !is_over;
                    let by_finger = touch::is_roomy(window) && !this.dragged;
                    (!done).then_some(is_over && !by_finger)
                });
                match busy {
                    Ok(Some(true)) => left = LINGER / 2,
                    Ok(Some(false)) => left = left.saturating_sub(STEP),
                    Ok(None) => left = Duration::ZERO,
                    Err(_) => return,
                }
            }
            let _ = this.update_in(cx, |this, window, cx| this.leave(window, cx));
        }));
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leaving = true;
        cx.notify();
        self._waiting = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(motion::QUICK).await;
            let _ = this.update_in(cx, |this, window, cx| this.close(window, cx));
        }));
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = window.window_handle().downcast::<Self>();
        cx.defer(move |cx| {
            let Some(own) = own else { return };
            Snipeek::update(cx, |snipeek| {
                snipeek.thumbnail.take_if(|window| *window == own);
            });
            remove(own, cx);
        });
    }

    fn pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Product { image, marks, .. } = self.product.clone();
        self.close(window, cx);
        cx.defer(move |cx| pin::open_at_mouse(image, marks, cx));
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let product = self.product.clone();
        self.close(window, cx);
        cx.defer(move |cx| output::copy_again(product, cx));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let product = self.product.clone();
        self.close(window, cx);
        cx.defer(move |cx| output::save_again(product, cx));
    }

    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.reveal_path(&self.file);
        self.close(window, cx);
    }
}

fn picture(surface: Surface, size: (f32, f32)) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let zoom = size.0 / surface.size().0;
            surface.paint_in(bounds, RADIUS, bounds.origin, zoom, window);
        },
    )
    .w(px(size.0))
    .h(px(size.1))
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .opacity(0.8)
            .child(picture(self.picture.clone(), self.size))
    }
}

impl Render for Thumbnail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let theme = Theme::get(cx);
        let always = touch::is_roomy(window);
        let side = if always { 36. } else { 28. };
        type Act = fn(&mut Thumbnail, &mut Window, &mut Context<Thumbnail>);
        let button = |id: &'static str, name: IconName, hint: &'static str, act: Act| {
            div()
                .id(id)
                .size(px(side))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS))
                .bg(rgba(0xffffffe6))
                .text_color(rgba(0x18181bff))
                .hover(|style| style.bg(rgba(0xffffffff)))
                .active(|style| style.bg(rgba(0xd4d4d8ff)))
                .child(icon(name, 15.))
                .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                    if *is_over {
                        this.hint = Some(hint);
                    } else {
                        this.hint.take_if(|own| *own == hint);
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    act(this, window, cx);
                }))
        };
        let last = match self.is_saved {
            true => button(
                "reveal",
                IconName::FolderOpen,
                tr("在「访达」中显示", "Show in Finder"),
                Self::reveal,
            ),
            false => button("save", IconName::Download, tr("保存", "Save"), Self::save),
        };
        let veil = div()
            .absolute()
            .inset_0()
            .rounded(px(RADIUS))
            .bg(rgba(0x00000066))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .child(button(
                "copy",
                IconName::Copy,
                tr("复制", "Copy"),
                Self::copy,
            ))
            .child(button("pin", IconName::Pin, tr("贴图", "Pin"), Self::pin))
            .child(last)
            .child(button(
                "close",
                IconName::X,
                tr("关闭", "Close"),
                Self::leave,
            ))
            .when(!always, |veil| {
                veil.opacity(0.)
                    .group_hover("thumbnail", |style| style.opacity(1.))
            });
        let label = self.hint.unwrap_or(match self.is_saved {
            true => output::saved_label(self.has_light),
            false => tr("已复制", "Copied"),
        });
        let label = div()
            .absolute()
            .left(px(6.))
            .bottom(px(6.))
            .px(px(6.))
            .rounded(px(4.))
            .bg(rgba(0x18181bcc))
            .text_color(rgba(0xffffffff))
            .text_size(px(11.))
            .line_height(px(18.))
            .child(label);
        let (surface, size) = (self.picture.clone(), self.size);
        let this = cx.entity();
        let card = ui::panel(cx)
            .id("card")
            .group("thumbnail")
            .p(px(PADDING))
            .cursor_grab()
            .on_drag(self.file.clone(), move |_, _, _, cx| {
                let picture = surface.clone();
                cx.new(|_| Dragged { picture, size })
            })
            .external_drag_payload(move |file: &PathBuf, _, cx| {
                this.update(cx, |this, _| this.dragged = true);
                let files = FileDragPaths::new([(file.clone(), false)]);
                Some(ExternalDragPayload::Files(files))
            })
            .child(
                div()
                    .relative()
                    .w(px(self.room.0))
                    .h(px(self.room.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS))
                    .overflow_hidden()
                    .bg(theme.track)
                    .child(picture(self.picture.clone(), self.size))
                    .child(veil)
                    .child(label),
            );
        let whole = div().size_full().p(px(float::MARGIN)).child(card);
        if self.leaving {
            motion::vanish(whole, "out")
        } else {
            motion::appear(whole, "in", 10.)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_fit_and_small_ones_keep_their_size() {
        assert_eq!(fitted((4400., 1000.), 2.), (220., 50.));
        assert_eq!(fitted((1000., 3000.), 2.), (50., 150.));
        assert_eq!(fitted((100., 60.), 2.), (50., 30.));
    }

    #[test]
    fn only_files_of_earlier_days_are_removed() {
        let folder = std::env::temp_dir().join(format!("snipeek-old-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.png"), b"a").unwrap();
        remove_old(&folder, SystemTime::now()).unwrap();
        assert!(folder.join("a.png").exists());
        remove_old(&folder, SystemTime::now() + DAY * 2).unwrap();
        assert!(!folder.join("a.png").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

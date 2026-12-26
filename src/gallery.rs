//! The window with all captures and the search through their text.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use chrono::{DateTime, Datelike, Local};
use gpui::{
    App, AppContext, BorderStyle, Bounds, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyDownEvent, ParentElement, Point, PromptLevel, Render, ScrollStrategy,
    SharedString, Styled, Subscription, Task, UniformListScrollHandle, Window, WindowBounds,
    WindowOptions, canvas, div, fill, outline, point, prelude::*, px, rgba, size, uniform_list,
};
use snipeek_core::ocr::{find, full_text};
use snipeek_core::{Bitmap, Rect, render};
use snipeek_platform::pasteboard;
use snipeek_store::Shot;

use crate::app::Snipeek;
use crate::lang::tr;
use crate::output::{self, Product};
use crate::surface::{Surface, place};
use crate::text_input::{TextEvent, TextInput};
use crate::theme::{RADIUS, Theme};
use crate::ui::{self, IconButton, IconName, divider, icon};
use crate::{notice, overlay, pin, touch};

const MOST: usize = 2000;
/// The height of a row and the space under it.
const ROW: (f32, f32) = (64., 2.);
const LIST: f32 = 296.;
/// The space around the list and around the picture.
const EDGE: (f32, f32) = (10., 32.);
/// The room for a small picture in a row, in points.
const SMALL: (f32, f32) = (68., 46.);

pub struct Gallery {
    focus: FocusHandle,
    search: Entity<TextInput>,
    shots: Vec<Shot>,
    chosen: usize,
    small: HashMap<i64, Surface>,
    loading: HashSet<i64>,
    /// The picture shown large, with its marks drawn in.
    large: Option<(i64, Surface)>,
    scroll: UniformListScrollHandle,
    _showing: Option<Task<()>>,
    _typing: Subscription,
}

pub fn open(cx: &mut App) {
    show(cx);
    cx.activate(true);
}

/// Shows the window without taking the keyboard from another app.
pub fn show(cx: &mut App) {
    if let Some(window) = Snipeek::get(cx).gallery {
        let shown = window.update(cx, |_, window, _| window.activate_window());
        if shown.is_ok() {
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(1040.), px(680.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(720.), px(420.))),
        titlebar: Some(ui::own_title_bar(tr("历史记录", "History"))),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    let window = cx.open_window(options, |window, cx| {
        touch::listen(window, cx);
        let view = cx.new(|cx| Gallery::new(window, cx));
        window.focus(&view.read(cx).search.focus_handle(cx), cx);
        view
    });
    match window {
        Ok(window) => Snipeek::update(cx, |snipeek| snipeek.gallery = Some(window)),
        Err(error) => output::failed(tr("未能打开历史记录", "Couldn’t open history"), &error, cx),
    }
}

impl Focusable for Gallery {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            TextInput::new("", cx).placeholder(tr("搜索图片里的文字", "Search text in captures"))
        });
        let typing = cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            TextEvent::Changed => {
                this.chosen = 0;
                this.reload(window, cx);
            }
            TextEvent::Submitted => this.copy(cx),
            TextEvent::Cancelled => {
                if this.search.read(cx).text().is_empty() {
                    window.remove_window();
                } else {
                    this.search.update(cx, |search, cx| search.set_text("", cx));
                }
            }
        });
        let mut gallery = Self {
            focus: cx.focus_handle(),
            search,
            shots: Vec::new(),
            chosen: 0,
            small: HashMap::new(),
            loading: HashSet::new(),
            large: None,
            scroll: UniformListScrollHandle::new(),
            _showing: None,
            _typing: typing,
        };
        gallery.reload(window, cx);
        gallery
    }

    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().to_owned();
        let found = Snipeek::get(cx)
            .history
            .lock()
            .unwrap()
            .search(&query, MOST);
        self.shots = found.unwrap_or_else(|error| {
            eprintln!("the search failed: {error:#}");
            Vec::new()
        });
        self.chosen = self.chosen.min(self.shots.len().saturating_sub(1));
        self.show(window, cx);
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.shots.len() && index != self.chosen {
            self.chosen = index;
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            self.show(window, cx);
            cx.notify();
        }
    }

    /// Loads the chosen picture in full.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shot) = self.shots.get(self.chosen).cloned() else {
            self.replace_large(None, window, cx);
            return;
        };
        if self.large.as_ref().is_some_and(|(id, _)| *id == shot.id) {
            return;
        }
        let id = shot.id;
        let picture = load(shot, cx);
        self._showing = Some(cx.spawn_in(window, async move |this, cx| {
            let picture = picture.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let large = match picture {
                    Ok(picture) => Some((id, Surface::new(&picture))),
                    Err(error) => {
                        eprintln!("a capture cannot be read: {error:#}");
                        None
                    }
                };
                this.replace_large(large, window, cx);
            });
        }));
    }

    fn replace_large(
        &mut self,
        large: Option<(i64, Surface)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, old)) = std::mem::replace(&mut self.large, large) {
            old.release(window, cx);
        }
        cx.notify();
    }

    /// Makes the small picture of a row that has come into sight.
    fn load_small(&mut self, shot: &Shot, window: &mut Window, cx: &mut Context<Self>) {
        if self.small.contains_key(&shot.id) || !self.loading.insert(shot.id) {
            return;
        }
        let id = shot.id;
        let picture = load(shot.clone(), cx);
        let dense = window.scale_factor();
        cx.spawn(async move |this, cx| {
            let small = cx
                .background_spawn(async move {
                    let picture = picture.await?;
                    let (width, height) = (picture.width as f32, picture.height as f32);
                    let zoom = (SMALL.0 * dense / width)
                        .max(SMALL.1 * dense / height)
                        .min(1.);
                    // Long captures show their beginning.
                    let most = Rect::new(0., 0., width, (SMALL.1 * dense / zoom).min(height));
                    let part = picture.crop(most)?;
                    let small = part.resize(
                        (width * zoom).round() as u32,
                        (most.height * zoom).round() as u32,
                    )?;
                    anyhow::Ok(Surface::new(&small))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(small) = small {
                    this.small.insert(id, small);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn shot(&self) -> Option<&Shot> {
        self.shots.get(self.chosen)
    }

    /// Reads the chosen capture and hands it to `then`.
    fn with_product(&self, cx: &mut Context<Self>, then: impl FnOnce(Product, &mut App) + 'static) {
        let Some(shot) = self.shot().cloned() else {
            return;
        };
        let history = Snipeek::get(cx).history.clone();
        cx.spawn(async move |_, cx| {
            let product = cx
                .background_spawn(async move {
                    let path = history.lock().unwrap().image_path(shot.id);
                    anyhow::Ok(Product {
                        image: Bitmap::decode(&std::fs::read(path)?, shot.scale)?,
                        marks: shot.marks,
                        app: shot.app,
                        title: shot.title,
                        screen: None,
                        on_backdrop: false,
                    })
                })
                .await;
            cx.update(|cx| match product {
                Ok(product) => then(product, cx),
                Err(error) => {
                    output::failed(tr("未能读取图片", "Couldn’t read the image"), &error, cx)
                }
            });
        })
        .detach();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        self.with_product(cx, output::copy_again);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.with_product(cx, output::save_again);
    }

    fn save_as(&mut self, cx: &mut Context<Self>) {
        self.with_product(cx, |product, cx| output::save_as(product, false, cx));
    }

    fn pin(&mut self, cx: &mut Context<Self>) {
        self.with_product(cx, |product, cx| {
            pin::open_at_mouse(product.image, product.marks, cx);
        });
    }

    fn copy_text(&mut self, cx: &mut Context<Self>) {
        let Some(lines) = self.shot().and_then(|shot| shot.lines.as_ref()) else {
            return;
        };
        match pasteboard::copy_text(&full_text(lines)) {
            Ok(()) => notice::show(tr("已复制文字", "Text copied"), cx),
            Err(error) => output::failed(tr("未能复制文字", "Couldn’t copy the text"), &error, cx),
        }
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.shot().map(|shot| shot.id) else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            tr("删除该截图？", "Delete this capture?"),
            Some(tr("删除后，将无法恢复。", "You can’t undo this.")),
            &[tr("删除", "Delete"), tr("取消", "Cancel")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let deleted = Snipeek::get(cx).history.lock().unwrap().delete(id);
                if let Err(error) = deleted {
                    output::failed(
                        tr("未能删除截图", "Couldn’t delete the capture"),
                        &error,
                        cx,
                    );
                }
                if let Some(small) = this.small.remove(&id) {
                    small.release(window, cx);
                }
                this.reload(window, cx);
            });
        })
        .detach();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let command = key.modifiers.platform;
        match key.key.as_str() {
            "up" => self.choose(self.chosen.saturating_sub(1), window, cx),
            "down" => self.choose(self.chosen + 1, window, cx),
            "w" if command => window.remove_window(),
            "c" if command && key.modifiers.shift => self.copy_text(cx),
            "c" if command => self.copy(cx),
            "s" if command && key.modifiers.shift => self.save_as(cx),
            "s" if command => self.save(cx),
            "p" if command => self.pin(cx),
            "f" if command => window.focus(&self.search.focus_handle(cx), cx),
            "backspace" if command => self.delete(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shot = self.shots[index].clone();
        self.load_small(&shot, window, cx);
        let theme = Theme::get(cx);
        let (small, dense) = (self.small.get(&shot.id).cloned(), window.scale_factor());
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let Some(small) = &small else { return };
                let (width, _) = small.size();
                let aside = (bounds.size.width - px(width / dense)) / 2.;
                let at = point(bounds.left() + aside, bounds.top());
                small.paint_in(bounds, RADIUS - 1., at, 1. / dense, window);
            },
        );
        let query = self.search.read(cx).text().to_owned();
        let snippet = snippet(&shot, &query);
        let name = if shot.app.is_empty() {
            tr("屏幕", "Screen").into()
        } else {
            shot.app.clone()
        };
        let chosen = index == self.chosen;
        let row = div()
            .id(("shot", index))
            .h(px(ROW.0))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(RADIUS + 2.))
            .when(chosen, |row| row.bg(theme.track))
            .when(!chosen, |row| row.hover(|style| style.bg(theme.hover)))
            .child(
                div()
                    .w(px(SMALL.0))
                    .h(px(SMALL.1))
                    .flex_none()
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(theme.line)
                    .bg(theme.panel)
                    .child(picture.size_full()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().min_w_0().truncate().child(name))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(theme.muted)
                                    .child(ago(shot.created_at, Local::now())),
                            ),
                    )
                    .children((!snippet.is_empty()).then(|| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(theme.muted)
                            .child(snippet)
                    })),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.choose(index, window, cx);
            }));
        div()
            .w_full()
            .h(px(ROW.0 + ROW.1))
            .px(px(EDGE.0))
            .child(row)
    }

    /// The bar over the picture, with what it shows and what can be done with it.
    fn head(&self, shot: Option<&Shot>, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let bar = ui::top_bar()
            .pl(px(EDGE.1))
            .pr(px(16.))
            .flex()
            .items_center()
            .gap(px(16.))
            .border_b_1()
            .border_color(theme.line);
        let name = |title: SharedString| {
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(title)
        };
        let Some(shot) = shot else {
            return bar.child(name(tr("历史记录", "History").into()));
        };
        let title = [shot.title.as_str(), &shot.app, tr("屏幕", "Screen")]
            .into_iter()
            .find(|title| !title.is_empty());
        let title = title.unwrap_or_default().to_owned();
        let size = overlay::size_label(shot.width as f32, shot.height as f32, shot.scale, cx);
        let button = |id: &'static str, icon, hint: &'static str, keys: &'static str| {
            IconButton::new(id, icon, hint).keys(keys)
        };
        let no_text = shot.lines.as_ref().is_none_or(Vec::is_empty);
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                button(
                    "text",
                    IconName::ScanText,
                    tr("复制文字", "Copy text"),
                    "⇧⌘C",
                )
                .disabled(no_text)
                .on_click(cx.listener(|this, _, _, cx| this.copy_text(cx))),
            )
            .child(
                button("delete", IconName::Trash2, tr("删除", "Delete"), "⌘⌫")
                    .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
            )
            .child(divider(cx))
            .child(
                button("pin", IconName::Pin, tr("贴图", "Pin"), "⌘P")
                    .on_click(cx.listener(|this, _, _, cx| this.pin(cx))),
            )
            .child(
                button("save", IconName::Download, tr("保存", "Save"), "⌘S")
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
            .child(
                button("copy", IconName::Copy, tr("复制", "Copy"), "⌘C")
                    .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
            );
        bar.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(name(title.into()))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme.muted)
                        .child(size),
                ),
        )
        .child(ui::in_top_bar(buttons))
    }

    /// The chosen capture, as large as there is room.
    fn picture(&self, shot: &Shot, cx: &mut Context<Self>) -> Div {
        let line = Theme::get(cx).line;
        let query = self.search.read(cx).text().to_owned();
        let found: Vec<Rect> = shot
            .lines
            .as_ref()
            .map(|lines| find(lines, &query))
            .unwrap_or_default();
        let large = self.large.as_ref().filter(|(id, _)| *id == shot.id);
        let large = large.map(|(_, surface)| surface.clone());
        let scale = shot.scale;
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let Some(large) = &large else { return };
                let (width, height) = large.size();
                let room = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                // Never larger than it was on the screen, where it would only be blurred.
                let zoom = (room.0 / width).min(room.1 / height).min(1. / scale);
                let origin = Point::new(
                    bounds.left() + px(((room.0 - width * zoom) / 2.).round()),
                    bounds.top() + px(((room.1 - height * zoom) / 2.).round()),
                );
                let whole = place(&Rect::new(0., 0., width, height), origin, zoom);
                large.paint(origin, zoom, window);
                // A picture as bright as the window would have no edge.
                let around = whole.dilate(px(1.));
                window.paint_quad(outline(around, line, BorderStyle::Solid));
                for rect in &found {
                    window.paint_quad(fill(place(rect, origin, zoom), rgba(0xf5a62366)));
                }
            },
        );
        div()
            .flex_1()
            .min_h_0()
            .p(px(EDGE.1))
            .child(picture.size_full())
    }

    fn nothing(&self, cx: &App) -> Div {
        let theme = Theme::get(cx);
        let (picture, text) = if self.search.read(cx).text().is_empty() {
            (IconName::Image, tr("暂无截图", "No captures yet"))
        } else {
            (IconName::SearchX, tr("没有找到相关截图", "No results"))
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            // The middle for the eye is a little higher.
            .pb(px(ui::TOP))
            .text_color(theme.muted)
            .child(icon(picture, 28.).text_color(theme.faint))
            .child(text)
    }

    fn side(&self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let view = cx.entity();
        let list = uniform_list(
            "shots",
            self.shots.len(),
            move |range: Range<usize>, window, cx| {
                view.update(cx, |this, cx| {
                    range
                        .map(|index| this.row(index, window, cx).into_any_element())
                        .collect()
                })
            },
        );
        let is_searching = !self.search.read(cx).text().is_empty();
        let clear = is_searching.then(|| {
            div()
                .id("clear-search")
                .flex_none()
                .p(px(3.))
                .rounded(px(RADIUS - 2.))
                .text_color(theme.muted)
                .hover(|style| style.text_color(theme.text))
                .child(icon(IconName::X, 14.))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.search.update(cx, |search, cx| search.set_text("", cx));
                    window.focus(&this.search.focus_handle(cx), cx);
                }))
        });
        let search = div()
            .h(px(32.))
            .flex_none()
            .mx(px(EDGE.0))
            .mb(px(10.))
            .pl(px(10.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(RADIUS + 2.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.panel)
            .child(icon(IconName::Search, 15.).text_color(theme.muted))
            .child(self.search.clone())
            .children(clear);
        div()
            .w(px(LIST))
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme.sunken)
            .border_r_1()
            .border_color(theme.line)
            .child(ui::top_bar())
            .child(search)
            .child(list.track_scroll(&self.scroll).flex_1())
    }
}

/// Reads a capture and draws its marks, off the main thread.
fn load(shot: Shot, cx: &App) -> Task<anyhow::Result<Bitmap>> {
    let path = Snipeek::get(cx).history.lock().unwrap().image_path(shot.id);
    cx.background_executor().spawn(async move {
        let image = Bitmap::decode(&std::fs::read(path)?, shot.scale)?;
        render::flatten(&image, &shot.marks)
    })
}

/// The line of a capture that answers the search, or else its title or first line.
fn snippet(shot: &Shot, query: &str) -> String {
    let lines = shot.lines.as_deref().unwrap_or_default();
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let matching = lines.iter().find(|line| {
        let text = line.text.to_lowercase();
        words.iter().any(|word| text.contains(word.as_str()))
    });
    match matching {
        Some(line) => line.text.clone(),
        None if !shot.title.is_empty() => shot.title.clone(),
        None => lines
            .first()
            .map(|line| line.text.clone())
            .unwrap_or_default(),
    }
}

fn ago(time: i64, now: DateTime<Local>) -> String {
    let Some(then) = DateTime::from_timestamp(time, 0).map(|then| then.with_timezone(&Local))
    else {
        return String::new();
    };
    let minutes = (now - then).num_minutes();
    let days = now
        .date_naive()
        .signed_duration_since(then.date_naive())
        .num_days();
    match (days, minutes) {
        (_, ..1) => tr("刚刚", "Just now").into(),
        (_, 1..60) => tr(format!("{minutes}分钟前"), format!("{minutes}m")),
        (0, _) => tr(
            format!("{}小时前", minutes / 60),
            format!("{}h", minutes / 60),
        ),
        (1, _) => tr("昨天", "Yesterday").into(),
        _ if then.year() == now.year() => then.format(tr("%-m月%-d日", "%b %-d")).to_string(),
        _ => then.format(tr("%Y年%-m月%-d日", "%b %-d, %Y")).to_string(),
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let theme = Theme::get(cx);
        let shot = self.shot().cloned();
        let content = match &shot {
            Some(shot) => self.picture(shot, cx),
            None => self.nothing(cx),
        };
        div()
            .size_full()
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
                    .flex()
                    .flex_col()
                    .child(self.head(shot.as_ref(), cx))
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn times_are_told_the_way_people_do() {
        crate::lang::set(snipeek_store::Language::Chinese);
        let now = Local.with_ymd_and_hms(2026, 3, 10, 15, 0, 0).unwrap();
        let told = |year, month, day, hour, minute| {
            let then = Local
                .with_ymd_and_hms(year, month, day, hour, minute, 0)
                .unwrap();
            ago(then.timestamp(), now)
        };
        assert_eq!(told(2026, 3, 10, 15, 0), "刚刚");
        assert_eq!(told(2026, 3, 10, 14, 48), "12分钟前");
        assert_eq!(told(2026, 3, 10, 9, 0), "6小时前");
        assert_eq!(told(2026, 3, 9, 9, 0), "昨天");
        assert_eq!(told(2026, 1, 5, 9, 0), "1月5日");
        assert_eq!(told(2025, 12, 31, 9, 0), "2025年12月31日");
    }
}

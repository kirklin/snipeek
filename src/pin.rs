//! Pictures that stay on top of everything else.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext, Context, FocusHandle, Focusable, HitboxBehavior, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement,
    PinchEvent, Pixels, Point, Render, ScrollDelta, ScrollEvent, Styled, Task, TouchPhase, Window,
    WindowHandle, canvas, div, fill, outline, prelude::*, px, rgba,
};
use serde::{Deserialize, Serialize};
use snipeek_core::annotation::Annotation;
use snipeek_core::color::ColorFormat;
use snipeek_core::{Bitmap, Rect, card, diff, layout, render};
use snipeek_platform::capture::{self, AreaCapture};
use snipeek_platform::panel;
use snipeek_platform::pasteboard::{self, Content};
use snipeek_platform::tray::Entry;

use crate::app::{self, Snipeek};
use crate::editor::{Editor, EditorHost};
use crate::float::{self, floating};
use crate::lang::tr;
use crate::output::{self, Product};
use crate::palette::Palette;
use crate::scrub::Moment;
use crate::surface::{Surface, locate, place};
use crate::theme::Theme;
use crate::tool::Tool;
use crate::toolbar::{self, Stand, is_panel_above};
use crate::touch::{self, Canvas, Stroke};
use crate::{motion, notice, ui};

type At = snipeek_core::Point;

const ZOOMS: (f32, f32) = (0.1, 8.);
/// How often a window that moves by itself is moved.
const FRAME: Duration = Duration::from_millis(8);
/// Colors this far apart are not told apart when comparing, as text is never drawn quite alike.
const TOLERANCE: u8 = 24;

pub struct Pin {
    id: u64,
    editor: Editor,
    surface: Surface,
    focus: FocusHandle,
    /// Where the picture is, in points from the top left of the main display.
    frame: Rect,
    zoom: f32,
    opacity: f32,
    click_through: bool,
    /// Where in the picture the mouse took hold of it.
    grab: Option<At>,
    tools: Option<WindowHandle<Tools>>,
    /// Where the toolbar was dragged to, from the corner of the picture, and where in the toolbar
    /// the mouse has hold of it.
    bar_at: Option<At>,
    bar_grab: Option<At>,
    compare: Option<Compare>,
    /// Counts the pictures this pin has had, as turning it makes a new one.
    version: u32,
    stroke: Stroke,
    /// Where the middle of two fingers was.
    pinched: Option<At>,
    /// The size it is growing or shrinking to.
    zooming: Option<(f32, Task<()>)>,
    _fading: Option<Task<()>>,
}

/// A pin as it comes back when the app is opened again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Saved {
    file: String,
    scale: f32,
    marks: Vec<Annotation>,
    frame: Rect,
    zoom: f32,
    opacity: f32,
}

struct Compare {
    result: Option<(diff::Diff, Surface)>,
    _watching: Task<()>,
}

/// The toolbar of a pin, which is a window of its own as pins can be tiny.
struct Tools {
    pin: gpui::Entity<Pin>,
    /// How high the panel is that the window has room for.
    panel: Option<f32>,
    _changes: gpui::Subscription,
}

impl Focusable for Pin {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorHost for Pin {
    fn editor(&mut self) -> &mut Editor {
        &mut self.editor
    }

    fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn drag_bar(
        &mut self,
        _: Point<Pixels>,
        moment: Moment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The window of the toolbar moves along, so only the screen holds still.
        let mouse = touch::pointer();
        match moment {
            Moment::Down { clicks } => {
                if clicks == 2 {
                    self.bar_at = None;
                }
                let roomy = touch::is_roomy(window);
                let panel = toolbar::panel_height(&self.editor, roomy, cx);
                let (frame, stand) = tools_place(&self.frame, self.bar_at, roomy, panel);
                let (x, y) = (frame.x + stand.left, frame.y + stand.top);
                self.bar_grab = (clicks != 2).then(|| At::new(mouse.x - x, mouse.y - y));
            }
            Moment::Move => {
                let Some(grab) = self.bar_grab else { return };
                let (x, y) = (mouse.x - grab.x, mouse.y - grab.y);
                self.bar_at = Some(At::new(x - self.frame.x, y - self.frame.y));
            }
            Moment::Up => self.bar_grab = None,
        }
        self.place_tools(cx);
    }
}

/// Pins a picture with its corner at `at`.
pub fn open_at(image: Bitmap, marks: Vec<Annotation>, at: At, cx: &mut App) {
    let size = (
        image.width as f32 / image.scale,
        image.height as f32 / image.scale,
    );
    // It takes the place of what is on the screen, which must not blink.
    open(
        image,
        marks,
        Rect::new(at.x, at.y, size.0, size.1),
        1.,
        false,
        cx,
    );
}

/// Pins a picture at the mouse, smaller when it would not fit on the display.
pub fn open_at_mouse(image: Bitmap, marks: Vec<Annotation>, cx: &mut App) {
    let mouse = touch::pointer();
    let free = float::free_space(mouse);
    let (width, height) = (
        image.width as f32 / image.scale,
        image.height as f32 / image.scale,
    );
    let zoom = (free.width * 0.8 / width)
        .min(free.height * 0.9 / height)
        .min(1.);
    let (width, height) = (width * zoom, height * zoom);
    let x = (mouse.x - width / 2.).clamp(free.x, (free.right() - width).max(free.x));
    let y = (mouse.y - height / 2.).clamp(free.y, (free.bottom() - height).max(free.y));
    open(image, marks, Rect::new(x, y, width, height), zoom, true, cx);
}

/// Pins a picture at the mouse with the tools to draw on it.
pub fn open_to_mark(image: Bitmap, marks: Vec<Annotation>, cx: &mut App) {
    let count = Snipeek::get(cx).pins.len();
    open_at_mouse(image, marks, cx);
    if let Some((_, pin)) = Snipeek::get(cx).pins.get(count).cloned() {
        let _ = pin.update(cx, |pin, window, cx| pin.toggle_tools(window, cx));
    }
}

fn open(image: Bitmap, marks: Vec<Annotation>, frame: Rect, zoom: f32, fades: bool, cx: &mut App) {
    let id = Snipeek::update(cx, |snipeek| {
        snipeek.next_pin += 1;
        snipeek.next_pin
    });
    let window = floating(frame, true, cx, |window, cx| {
        let pin = cx.new(|cx| Pin {
            id,
            surface: Surface::new(&image),
            editor: Editor::new(image, marks, &Snipeek::get(cx).settings),
            focus: cx.focus_handle(),
            frame,
            zoom,
            opacity: 1.,
            click_through: false,
            grab: None,
            tools: None,
            bar_at: None,
            bar_grab: None,
            compare: None,
            version: 0,
            stroke: Stroke::default(),
            pinched: None,
            zooming: None,
            _fading: None,
        });
        pin.update(cx, |pin, cx| {
            pin.write_picture(cx);
            if fades && !cx.reduce_motion() {
                pin.fade(true, window, cx);
            }
        });
        window.focus(&pin.focus_handle(cx), cx);
        pin
    });
    match window {
        Ok(window) => Snipeek::update(cx, |snipeek| snipeek.pins.push((id, window))),
        Err(error) => output::failed(tr("未能贴图", "Couldn’t pin"), &error, cx),
    }
}

/// Pins what is on the clipboard: images, image files, colors or text.
pub fn from_clipboard(cx: &mut App) {
    let scale = 2.;
    let images: Vec<Bitmap> = match pasteboard::read() {
        Some(Content::Image(image)) => vec![image],
        Some(Content::Files(files)) => files
            .iter()
            .filter_map(|file| pasteboard::read_image(file).ok())
            .collect(),
        Some(Content::Text(text)) => {
            let picture = match snipeek_core::color::parse(&text) {
                Some(color) => card::from_color(color, &ColorFormat::Hex.write(color), scale),
                None => card::from_text(&text, scale),
            };
            picture.into_iter().collect()
        }
        None => Vec::new(),
    };
    if images.is_empty() {
        notice::show(
            tr(
                "剪贴板里没有可以贴的内容",
                "Nothing to pin on the clipboard",
            ),
            cx,
        );
    }
    for image in images {
        open_at_mouse(image, Vec::new(), cx);
    }
}

fn folder(cx: &App) -> PathBuf {
    Snipeek::get(cx).home.join("pins")
}

/// Brings back the pins of the last time, then writes down every change to them.
pub fn restore(cx: &mut App) {
    let folder = folder(cx);
    cx.spawn(async move |cx| {
        let from = folder.clone();
        let pins = cx.background_spawn(async move { read(&from) }).await;
        cx.update(|cx| {
            for (saved, image) in pins {
                let frame = in_sight(saved.frame);
                let id = Snipeek::get(cx).next_pin + 1;
                open(image, saved.marks, frame, saved.zoom, false, cx);
                let window = Snipeek::get(cx).pins.iter().find(|(other, _)| *other == id);
                if let Some((_, window)) = window.cloned() {
                    let _ = window.update(cx, |pin, window, cx| {
                        pin.set_opacity(saved.opacity, window, cx)
                    });
                }
            }
        });
        let mut written = None;
        loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let pins = cx.update(all_saved);
            if written.as_ref() == Some(&pins) {
                continue;
            }
            let (list, to) = (pins.clone(), folder.clone());
            let result = cx
                .background_spawn(async move { write(&to, &list, Duration::from_secs(10)) })
                .await;
            if let Err(error) = result {
                eprintln!("the pins cannot be kept: {error:#}");
            }
            written = Some(pins);
        }
    })
    .detach();
}

fn all_saved(cx: &mut App) -> Vec<Saved> {
    let pins = Snipeek::get(cx).pins.clone();
    pins.iter()
        .filter_map(|(_, pin)| pin.read(cx).ok())
        .map(Pin::saved)
        .collect()
}

fn read(folder: &Path) -> Vec<(Saved, Bitmap)> {
    let Ok(list) = std::fs::read(folder.join("pins.json")) else {
        return Vec::new();
    };
    let list: Vec<Saved> = serde_json::from_slice(&list).unwrap_or_default();
    list.into_iter()
        .filter_map(|saved| {
            let bytes = std::fs::read(folder.join(&saved.file)).ok()?;
            let image = Bitmap::decode(&bytes, saved.scale).ok()?;
            Some((saved, image))
        })
        .collect()
}

/// Writes the list and removes the pictures of pins that are gone. Those younger than `grace`
/// stay, as they may belong to a pin that was opened after the list was made.
fn write(folder: &Path, pins: &[Saved], grace: Duration) -> anyhow::Result<()> {
    std::fs::create_dir_all(folder)?;
    let draft = folder.join("pins.new");
    std::fs::write(&draft, serde_json::to_vec(pins)?)?;
    std::fs::rename(draft, folder.join("pins.json"))?;
    for entry in std::fs::read_dir(folder)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let age = entry.metadata()?.modified()?.elapsed().unwrap_or_default();
        let gone = age >= grace && !pins.iter().any(|pin| pin.file == name);
        if name.ends_with(".png") && gone {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// The frame itself, or one on the main display when its own display is gone.
fn in_sight(frame: Rect) -> Rect {
    let displays = panel::displays().unwrap_or_default();
    let visible = |whole: &Rect| {
        let part = whole.intersect(&frame);
        part.width > 20. && part.height > 20.
    };
    if displays.is_empty() || displays.iter().any(|(whole, _)| visible(whole)) {
        return frame;
    }
    let free = displays[0].1;
    Rect::new(free.x + 40., free.y + 40., frame.width, frame.height)
}

impl Pin {
    fn file(&self) -> String {
        format!("{}-{}.png", self.id, self.version)
    }

    fn saved(&self) -> Saved {
        Saved {
            file: self.file(),
            scale: self.editor.base.scale,
            marks: self.editor.document.items().to_vec(),
            frame: self.frame,
            zoom: self.zoom,
            opacity: self.opacity,
        }
    }

    fn write_picture(&self, cx: &mut Context<Self>) {
        let (image, path) = (self.editor.base.clone(), folder(cx).join(self.file()));
        cx.background_spawn(async move {
            let write = || -> anyhow::Result<()> {
                std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
                std::fs::write(&path, image.to_kept_png()?)?;
                Ok(())
            };
            if let Err(error) = write() {
                eprintln!("a pin cannot be kept: {error:#}");
            }
        })
        .detach();
    }

    fn scale(&self) -> f32 {
        self.zoom / self.editor.base.scale
    }

    fn at(&self, position: Point<Pixels>) -> At {
        locate(position, Point::default(), self.scale())
    }

    fn place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        float::place(window, self.frame, cx);
        self.place_tools(cx);
    }

    fn place_tools(&self, cx: &mut Context<Self>) {
        if let Some(tools) = self.tools {
            // The rows may have to change places.
            cx.notify();
            // The toolbar may be in the middle of telling this pin about a click.
            let this = cx.entity();
            cx.defer(move |cx| {
                let _ = tools.update(cx, |tools, window, cx| {
                    let roomy = touch::is_roomy(window);
                    let pin = this.read(cx);
                    let panel = toolbar::panel_height(&pin.editor, roomy, cx);
                    let (frame, _) = tools_place(&pin.frame, pin.bar_at, roomy, panel);
                    tools.panel = panel;
                    float::place(window, frame, cx);
                });
            });
        }
    }

    /// Changes the size and keeps the point under `anchor`, given from the corner, in place.
    fn set_zoom(&mut self, zoom: f32, anchor: At, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = zoom.clamp(ZOOMS.0, ZOOMS.1);
        let image = &self.editor.base;
        let smallest = 24. * image.scale / image.width.min(image.height) as f32;
        let zoom = zoom.max(smallest.min(1.));
        let ratio = zoom / self.zoom;
        self.zoom = zoom;
        self.frame = Rect::new(
            self.frame.x + anchor.x * (1. - ratio),
            self.frame.y + anchor.y * (1. - ratio),
            image.width as f32 / image.scale * zoom,
            image.height as f32 / image.scale * zoom,
        );
        self.place(window, cx);
        cx.notify();
    }

    /// Goes to a size over a moment, as far as that is from a single step of a key or a wheel.
    /// `anchor` is as in `set_zoom`.
    fn glide_to(&mut self, zoom: f32, anchor: At, window: &mut Window, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return self.set_zoom(zoom, anchor, window, cx);
        }
        let zoom = zoom.clamp(ZOOMS.0, ZOOMS.1);
        let (from, start) = (self.zoom, Instant::now());
        // The same part of the picture stays under the anchor while the picture grows.
        let (x, y) = (anchor.x / self.frame.width, anchor.y / self.frame.height);
        let going = cx.spawn_in(window, async move |this, cx| {
            loop {
                let part = start.elapsed().as_secs_f32() / motion::QUICK.as_secs_f32();
                let now = from * (zoom / from).powf(motion::ease(part));
                let going = this.update_in(cx, |this, window, cx| {
                    let anchor = At::new(this.frame.width * x, this.frame.height * y);
                    this.set_zoom(now, anchor, window, cx);
                });
                if part >= 1. || going.is_err() {
                    break;
                }
                cx.background_executor().timer(FRAME).await;
            }
            let _ = this.update(cx, |this, _| this.zooming = None);
        });
        self.zooming = Some((zoom, going));
    }

    /// The size this pin has, or will have in a moment.
    fn next_zoom(&self) -> f32 {
        self.zooming.as_ref().map_or(self.zoom, |(zoom, _)| *zoom)
    }

    /// Lets the pin come up, or go and take its window along.
    fn fade(&mut self, comes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let start = Instant::now();
        if comes {
            let _ = panel::set_opacity(window, 0.);
        }
        self._fading = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let part = start.elapsed().as_secs_f32() / motion::QUICK.as_secs_f32();
                let eased = motion::ease(part);
                let shown = if comes { eased } else { 1. - eased };
                let faded = this.update_in(cx, |this, window, cx| {
                    let _ = panel::set_opacity(window, this.opacity * shown);
                    if part >= 1. && !comes {
                        this.remove(window, cx);
                    }
                });
                if part >= 1. || faded.is_err() {
                    return;
                }
                cx.background_executor().timer(FRAME).await;
            }
        }));
    }

    fn set_opacity(&mut self, opacity: f32, window: &Window, cx: &mut Context<Self>) {
        self.opacity = opacity.clamp(0.1, 1.);
        let _ = panel::set_opacity(window, self.opacity);
        cx.notify();
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.zooming = None;
        self.editor.by_finger = self.stroke.is_down();
        let at = self.at(event.position);
        let zoom = self.scale();
        let (clicks, keys) = (event.click_count, event.modifiers);
        if self.tools.is_some() && self.editor.mouse_down(at, clicks, keys, zoom, window, cx) {
            return;
        }
        if event.click_count == 2 && self.tools.is_none() {
            self.close(window, cx);
            return;
        }
        let mouse = touch::pointer();
        self.grab = Some(At::new(mouse.x - self.frame.x, mouse.y - self.frame.y));
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(grab) = self.grab {
            let mouse = touch::pointer();
            (self.frame.x, self.frame.y) = (mouse.x - grab.x, mouse.y - grab.y);
            self.place(window, cx);
        } else {
            self.editor
                .mouse_move(self.at(event.position), event.modifiers, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.grab = None;
        self.editor.mouse_up(cx);
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (lines, steps) = match event.delta {
            ScrollDelta::Lines(lines) => (lines.y, true),
            ScrollDelta::Pixels(pixels) => (pixels.y.as_f32() / 20., false),
        };
        let anchor = self.mouse();
        if event.modifiers.platform {
            self.set_opacity(self.opacity + lines * 0.05, window, cx);
        } else if steps {
            let zoom = self.next_zoom() * 1.08f32.powf(lines);
            self.glide_to(zoom, anchor, window, cx);
        } else {
            self.zooming = None;
            self.set_zoom(self.zoom * 1.08f32.powf(lines), anchor, window, cx);
        }
    }

    fn pinch(&mut self, event: &PinchEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.zooming = None;
        // Two fingers carry the picture along as they spread. On a trackpad the mouse stays.
        let place = touch::pointer();
        if let Some(last) = self.pinched {
            self.frame.x += place.x - last.x;
            self.frame.y += place.y - last.y;
        }
        let ended = matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled);
        self.pinched = (!ended).then_some(place);
        let anchor = self.mouse();
        self.set_zoom(self.zoom * (1. + event.delta), anchor, window, cx);
    }

    /// The mouse from the corner of the pin. Events that waited while the window changed still tell
    /// where it was in the old one, which made the picture shake.
    fn mouse(&self) -> At {
        let mouse = touch::pointer();
        At::new(
            (mouse.x - self.frame.x).clamp(0., self.frame.width),
            (mouse.y - self.frame.y).clamp(0., self.frame.height),
        )
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_typing() {
            return;
        }
        cx.stop_propagation();
        let key = &event.keystroke;
        if self.tools.is_some() && self.editor.key_down(key, window, cx) {
            return;
        }
        let (name, command, shift) = (
            key.key.as_str(),
            key.modifiers.platform,
            key.modifiers.shift,
        );
        match name {
            "escape" if self.tools.is_some() => self.toggle_tools(window, cx),
            "escape" => self.close(window, cx),
            "w" if command => self.close(window, cx),
            "c" if command => self.act("copy", window, cx),
            "s" if command && shift => self.act("save-as", window, cx),
            "s" if command => self.act("save", window, cx),
            "space" => self.toggle_tools(window, cx),
            "=" | "+" => self.zoom_middle(self.next_zoom() * 1.1, window, cx),
            "-" => self.zoom_middle(self.next_zoom() / 1.1, window, cx),
            "0" => self.zoom_middle(1., window, cx),
            "[" => self.set_opacity(self.opacity - 0.1, window, cx),
            "]" => self.set_opacity(self.opacity + 0.1, window, cx),
            "1" => self.act("left", window, cx),
            "2" => self.act("right", window, cx),
            "3" => self.act("flip-h", window, cx),
            "4" => self.act("flip-v", window, cx),
            "left" | "right" | "up" | "down" => {
                let step = if shift { 10. } else { 1. };
                match name {
                    "left" => self.frame.x -= step,
                    "right" => self.frame.x += step,
                    "up" => self.frame.y -= step,
                    _ => self.frame.y += step,
                }
                self.place(window, cx);
            }
            _ => {}
        }
    }

    fn zoom_middle(&mut self, zoom: f32, window: &mut Window, cx: &mut Context<Self>) {
        let middle = At::new(self.frame.width / 2., self.frame.height / 2.);
        self.glide_to(zoom, middle, window, cx);
    }

    /// Opens the menu at the mouse, or at a place in the window.
    fn menu(&mut self, at: Option<At>, window: &mut Window, cx: &mut Context<Self>) {
        let item = |id: &str, title: &str| Entry::Item {
            id: format!("pin:{}:{id}", self.id),
            title: title.into(),
            keys: None,
        };
        let check = |id: &str, title: &str, on| Entry::Check {
            id: format!("pin:{}:{id}", self.id),
            title: title.into(),
            on,
        };
        let entries = [
            item("copy", tr("复制", "Copy")),
            item("save", tr("保存", "Save")),
            item("save-as", tr("另存为...", "Save as...")),
            Entry::Line,
            check("tools", tr("标注", "Annotate"), self.tools.is_some()),
            check(
                "compare",
                tr("和屏幕对照", "Compare with screen"),
                self.compare.is_some(),
            ),
            check(
                "through",
                tr("鼠标穿透", "Click through"),
                self.click_through,
            ),
            Entry::Line,
            item("left", tr("向左旋转", "Rotate left")),
            item("right", tr("向右旋转", "Rotate right")),
            item("flip-h", tr("水平翻转", "Flip horizontal")),
            item("flip-v", tr("垂直翻转", "Flip vertical")),
            item("reset", tr("恢复原样", "Reset size and opacity")),
            Entry::Line,
            item("close", tr("关闭", "Close")),
            item("close-all", tr("关闭全部贴图", "Close all pins")),
        ];
        // The menu runs its own loop, which must not start inside of this event.
        cx.defer_in(window, move |_, window, _| {
            if let Err(error) = panel::show_menu(window, &entries, at) {
                eprintln!("the menu does not open: {error:#}");
            }
        });
    }

    /// Does what a menu item or a key stands for.
    pub fn act(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            "copy" | "save" | "save-as" => {
                self.editor.finish_typing(window, cx);
                let product = Product {
                    image: self.editor.base.clone(),
                    marks: self.editor.document.items().to_vec(),
                    app: tr("贴图", "Pin").into(),
                    title: String::new(),
                    screen: None,
                    on_backdrop: false,
                    is_kept: false,
                };
                match what {
                    "copy" => output::copy_pin(product, cx),
                    "save" => output::save_pin(product, cx),
                    _ => cx.defer(|cx| output::save_as(product, cx)),
                }
            }
            "tools" => self.toggle_tools(window, cx),
            "compare" => self.toggle_compare(window, cx),
            "through" => self.set_click_through(!self.click_through, window, cx),
            "left" => self.change(|image| image.rotate(3), window, cx),
            "right" => self.change(|image| image.rotate(1), window, cx),
            "flip-h" => self.change(|image| image.flip(false), window, cx),
            "flip-v" => self.change(|image| image.flip(true), window, cx),
            "reset" => {
                self.zoom_middle(1., window, cx);
                self.set_opacity(1., window, cx);
            }
            "close" => self.close(window, cx),
            "close-all" => cx.defer(app::close_pins),
            _ => {}
        }
    }

    /// Turns the picture together with its marks, which become part of it.
    fn change(
        &mut self,
        turn: impl FnOnce(&Bitmap) -> Bitmap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.finish_typing(window, cx);
        let Ok(flat) = render::flatten(&self.editor.base, self.editor.document.items()) else {
            return;
        };
        let image = turn(&flat);
        self.editor.release(window, cx);
        self.surface.release(window, cx);
        self.surface = Surface::new(&image);
        self.editor = Editor::new(image, Vec::new(), &Snipeek::get(cx).settings);
        self.version += 1;
        self.write_picture(cx);
        // The middle stays where it was.
        let (x, y) = (
            self.frame.x + self.frame.width / 2.,
            self.frame.y + self.frame.height / 2.,
        );
        let image = &self.editor.base;
        let (width, height) = (
            image.width as f32 * self.scale(),
            image.height as f32 * self.scale(),
        );
        self.frame = Rect::new(x - width / 2., y - height / 2., width, height);
        self.place(window, cx);
        cx.notify();
    }

    pub fn set_click_through(&mut self, through: bool, window: &Window, cx: &mut Context<Self>) {
        self.click_through = through;
        if let Err(error) = panel::set_click_through(window, through) {
            eprintln!("the pin keeps taking clicks: {error:#}");
        } else if through {
            let text = tr(
                "已开启鼠标穿透，可在菜单栏图标中关闭",
                "Clicks pass through. Turn this off from the menu bar.",
            );
            cx.defer(move |cx| notice::show(text, cx));
        }
        cx.notify();
    }

    pub fn is_click_through(&self) -> bool {
        self.click_through
    }

    fn toggle_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.set_tool(None, window, cx);
        if let Some(tools) = self.tools.take() {
            cx.defer(move |cx| {
                let _ = tools.update(cx, |_, window, _| window.remove_window());
            });
            return;
        }
        let roomy = window.last_input_was_touch();
        let (pin, (frame, _)) = (
            cx.entity(),
            tools_place(&self.frame, self.bar_at, roomy, None),
        );
        cx.defer(move |cx| {
            let view = pin.clone();
            let opened = floating(frame, false, cx, |window, cx| {
                touch::set_roomy(roomy, window);
                cx.new(|cx| Tools {
                    _changes: cx.observe_in(&view, window, Tools::follow),
                    pin: view,
                    panel: None,
                })
            });
            pin.update(cx, |pin, cx| {
                pin.tools = opened.ok();
                cx.notify();
            });
        });
    }

    /// Keeps comparing the picture with what is behind it on the screen.
    fn toggle_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.compare.take() {
            if let Some((_, surface)) = old.result {
                surface.release(window, cx);
            }
            cx.notify();
            return;
        }
        let watching = cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(work) = this.update_in(cx, |this, window, cx| this.comparison(window, cx))
                else {
                    return;
                };
                let result = cx.background_spawn(async move { work() }).await;
                let shown = this.update_in(cx, |this, window, cx| {
                    let result = result
                        .inspect_err(|error| eprintln!("comparing failed: {error:#}"))
                        .ok()
                        .map(|diff| {
                            let surface = Surface::new(&diff.overlay);
                            (diff, surface)
                        });
                    if let Some(compare) = &mut this.compare
                        && let Some((_, old)) = std::mem::replace(&mut compare.result, result)
                    {
                        old.release(window, cx);
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
            }
        });
        self.compare = Some(Compare {
            result: None,
            _watching: watching,
        });
        cx.notify();
    }

    fn comparison(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl FnOnce() -> anyhow::Result<diff::Diff> + Send + use<> {
        let (frame, design) = (self.frame, self.editor.base.clone());
        // Pins are looked through, as they are not what the picture is compared with.
        let mut pins: Vec<u32> = panel::window_id(window).into_iter().collect();
        let others: Vec<AnyWindowHandle> = Snipeek::get(cx)
            .pins
            .iter()
            .filter(|(id, _)| *id != self.id)
            .map(|(_, pin)| (*pin).into())
            .chain(self.tools.map(Into::into))
            .collect();
        for other in others {
            let id = other.update(cx, |_, window, _| panel::window_id(window));
            pins.extend(id.ok().and_then(Result::ok));
        }
        move || {
            let middle = At::new(frame.x + frame.width / 2., frame.y + frame.height / 2.);
            let (display, whole) = capture::display_frames()
                .into_iter()
                .find(|(_, whole)| whole.contains(middle))
                .ok_or_else(|| anyhow::anyhow!("the pin is off the screen"))?;
            let area = frame.translate(-whole.x, -whole.y);
            let screen = AreaCapture::new(display, area, &pins)?.take()?;
            let design = if (design.width, design.height) == (screen.width, screen.height) {
                design
            } else {
                design.resize(screen.width, screen.height)?
            };
            diff::compare(&design, &screen, TOLERANCE)
        }
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.release(window, cx);
        self.surface.release(window, cx);
        window.remove_window();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.compare, self.zooming, self.grab) = (None, None, None);
        let (id, tools) = (self.id, self.tools.take());
        if cx.reduce_motion() {
            self.remove(window, cx);
        } else {
            // What is behind it can be used at once.
            let _ = panel::set_click_through(window, true);
            self.fade(false, window, cx);
        }
        cx.defer(move |cx| {
            if let Some(tools) = tools {
                let _ = tools.update(cx, |_, window, _| window.remove_window());
            }
            Snipeek::update(cx, |snipeek| snipeek.pins.retain(|(other, _)| *other != id));
        });
    }
}

impl Canvas for Pin {
    fn stroke(&mut self) -> &mut Stroke {
        &mut self.stroke
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse_down(event, window, cx);
    }

    fn go(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse_move(event, window, cx);
    }

    fn release(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse_up(event, window, cx);
    }

    fn give_up(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.grab = None;
        self.editor.give_up(cx);
    }

    fn hold(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let at = At::new(at.x.as_f32(), at.y.as_f32());
        self.menu(Some(at), window, cx);
        true
    }
}

/// Where the window with the toolbar goes, and where in it the rows and the panel are. The frame
/// has room for the panel when that has a height.
fn tools_place(pin: &Rect, bar_at: Option<At>, roomy: bool, panel: Option<f32>) -> (Rect, Stand) {
    let width = toolbar::width(0, 0, roomy);
    let widest = width.max(toolbar::looks_width(roomy)).max(Palette::width());
    let (mut frame, left, second_above) = match bar_at {
        Some(at) => {
            let at = At::new(pin.x + at.x, pin.y + at.y);
            float::bar_dragged(pin, at, (width, widest), roomy)
        }
        None => {
            let (frame, second_above) = float::bar_beside(pin, widest, roomy);
            (frame, float::MARGIN, second_above)
        }
    };
    let first = ui::bar_height(roomy);
    let mut top = match second_above {
        true => frame.height - layout::GAP - first,
        false => layout::GAP,
    };
    let mut panel_above = second_above;
    if let Some(height) = panel {
        let free = float::free_space(At::new(
            frame.x + frame.width / 2.,
            frame.y + frame.height / 2.,
        ));
        let free = (free.y, free.bottom());
        panel_above = is_panel_above(frame.y + top, height, free, second_above, roomy);
        let second = match panel_above == second_above {
            true => ui::second_row(roomy),
            false => 0.,
        };
        let wanted = second + height + layout::GAP + float::MARGIN;
        if panel_above {
            let more = (wanted - top).max(0.);
            (frame.y, frame.height, top) = (frame.y - more, frame.height + more, top + more);
        } else {
            frame.height = frame.height.max(top + first + wanted);
        }
    }
    let stand = Stand {
        left,
        top,
        width,
        room: (frame.width, frame.height),
        second_above,
        panel_above,
    };
    (frame, stand)
}

impl Tools {
    /// Makes room for a panel when it opens and gives it back afterwards.
    fn follow(&mut self, pin: gpui::Entity<Pin>, window: &mut Window, cx: &mut Context<Self>) {
        let roomy = touch::is_roomy(window);
        let pin = pin.read(cx);
        let panel = toolbar::panel_height(&pin.editor, roomy, cx);
        if panel != self.panel {
            self.panel = panel;
            let (frame, _) = tools_place(&pin.frame, pin.bar_at, roomy, panel);
            cx.defer_in(window, move |_, window, cx| float::place(window, frame, cx));
        }
        cx.notify();
    }
}

impl Render for Tools {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        touch::begin(window);
        let roomy = touch::is_roomy(window);
        let pin = self.pin.read(cx);
        let (_, stand) = tools_place(&pin.frame, pin.bar_at, roomy, self.panel);
        let editor = &pin.editor;
        let tools = toolbar::tools(editor, &self.pin, cx);
        let (looks, open) = toolbar::around(editor, &self.pin, &stand, roomy, cx);
        let rise = |above: bool| if above { 6. } else { -6. };
        let (second, panel) = (rise(stand.second_above), rise(stand.panel_above));
        let bar = stand.bar(ui::panel(cx).p(px(3.)).child(tools));
        let pin = self.pin.clone();
        div()
            .size_full()
            .relative()
            // The window is larger than what shows of it, and a click there closes the panel.
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                pin.update(cx, |pin, cx| pin.editor.close_panels(cx));
            })
            .child(motion::appear(bar.occlude(), "tools", second))
            .children(looks.map(|looks| motion::appear(looks.occlude(), "looks", second)))
            .children(open.map(|open| motion::appear(open.occlude(), "panel", panel)))
    }
}

impl Render for Pin {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (surface, zoom) = (self.surface.clone(), self.scale());
        let picture = self.editor.picture(zoom, window, cx);
        let image = &self.editor.base;
        let whole = Rect::new(0., 0., image.width as f32, image.height as f32);
        let compared = self
            .compare
            .as_ref()
            .and_then(|compare| compare.result.as_ref());
        // The comparison was made in pixels of the screen, not of the picture.
        let differences = compared.map(|(diff, surface)| {
            let zoom = self.frame.width / diff.overlay.width as f32;
            (surface.clone(), diff.regions.clone(), zoom)
        });
        let room = window.viewport_size();
        let dropper = self.editor.loupe(Point::default(), zoom, room, cx);
        let is_drawing = self.editor.tool().is_some_and(|tool| tool != Tool::Select)
            || self.editor.is_picking_color();
        let theme = Theme::get(cx);
        let result = self.compare.as_ref().map(|_| match compared {
            None => tr("正在对照", "Comparing").to_owned(),
            Some((diff, _)) if diff.regions.is_empty() => tr("没有差异", "No difference").into(),
            Some((diff, _)) => {
                let (share, count) = (diff.changed * 100., diff.regions.len());
                tr(
                    format!("{share:.1}% 不同，共{count}处"),
                    format!("{share:.1}% differs in {count} places"),
                )
            }
        });
        let view = cx.entity();
        let painting = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                touch::follow(&view, hitbox, window);
                let origin = Point::default();
                surface.paint(origin, zoom, window);
                picture.paint(whole, origin, zoom, window, cx);
                if let Some((surface, regions, zoom)) = differences {
                    window.paint_quad(fill(bounds, rgba(0xffffff99)));
                    surface.paint(origin, zoom, window);
                    for region in &regions {
                        let area = place(region, origin, zoom);
                        window.paint_quad(outline(area, theme.accent, gpui::BorderStyle::Solid));
                    }
                }
                window.paint_quad(outline(bounds, rgba(0x00000033), gpui::BorderStyle::Solid));
            },
        );
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| {
                    touch::by_mouse();
                    this.mouse_down(event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| this.menu(None, window, cx)),
            )
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .on_pinch(cx.listener(Self::pinch))
            .on_key_down(cx.listener(Self::key_down))
            .child(painting.absolute().size_full())
            .children(self.editor.keyboard(cx))
            .children(dropper)
            .when(is_drawing, |root| root.cursor_crosshair())
            .when_some(result, |root, text| {
                root.child(
                    div()
                        .absolute()
                        .left(px(6.))
                        .bottom(px(6.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(theme.accent)
                        .text_color(theme.on_accent)
                        .text_size(px(11.))
                        .line_height(px(18.))
                        .child(text),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_come_back_and_pictures_of_closed_ones_go() {
        let folder = std::env::temp_dir().join(format!("snipeek-pins-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let image = Bitmap::new(4, 2, 2., vec![255; 32]).unwrap();
        for name in ["1-0.png", "2-0.png"] {
            std::fs::write(folder.join(name), image.to_png().unwrap()).unwrap();
        }
        let kept = Saved {
            file: "1-0.png".into(),
            scale: 2.,
            marks: Vec::new(),
            frame: Rect::new(10., 20., 2., 1.),
            zoom: 1.,
            opacity: 0.5,
        };
        write(
            &folder,
            std::slice::from_ref(&kept),
            Duration::from_secs(60),
        )
        .unwrap();
        assert!(folder.join("2-0.png").exists());
        write(&folder, std::slice::from_ref(&kept), Duration::ZERO).unwrap();
        let back = read(&folder);
        assert_eq!(back.len(), 1);
        assert_eq!((&back[0].0, back[0].1.width), (&kept, 4));
        assert!(!folder.join("2-0.png").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}

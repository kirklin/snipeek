//! Drawing and changing marks on a picture, wherever the picture is shown.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    App, AppContext, BorderStyle, Bounds, ContentMask, Context, Div, Entity, FocusHandle,
    Focusable, Keystroke, Modifiers, Pixels, Point, Render, Rgba, Size, Subscription, Window, div,
    fill, point, prelude::*, px, quad, rgba, size,
};
use snipeek_core::annotation::{
    Annotation, Color, Document, Form, Handle, Look, Order, Shape, Style, USUAL_SHADE,
};
use snipeek_core::color::ColorFormat;
use snipeek_core::snap::{Guide, snap};
use snipeek_core::text::{self, Font};
use snipeek_core::{Bitmap, Rect, render};
use snipeek_store::Settings;

use crate::app::Snipeek;
use crate::fonts::{self, Fonts, FontsEvent};
use crate::palette::{KEPT, Palette, PaletteEvent};
use crate::scrub::Moment;
use crate::surface::{Surface, place, place_whole};
use crate::text_input::{TextEvent, TextInput};
use crate::tool::{COLORS, Tool, look_of, put_on, shade_of};
use crate::{loupe, theme, ui};

type At = snipeek_core::Point;

/// How far a copy lies from what it was made of, in points.
const COPY_OFF: f32 = 12.;
/// The pixels shown when a color is taken from the picture, and how large they are.
const LOUPE: (i32, i32) = (11, 11);
const LOUPE_CELL: f32 = 9.;

/// The view an editor is part of.
pub trait EditorHost: Render + Sized + 'static {
    fn editor(&mut self) -> &mut Editor;
    /// What gets the keyboard back when a text is finished.
    fn focus(&self) -> FocusHandle;
    /// Moves the toolbar along with the mouse or the finger that is at a point of its window.
    fn drag_bar(
        &mut self,
        at: Point<Pixels>,
        moment: Moment,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
}

enum Drag {
    Draw {
        from: At,
    },
    Move {
        /// The mark under the mouse, which alone stays chosen when it is let go without a move.
        id: u64,
        from: At,
        /// Where the chosen marks were together, and how far they have come from there.
        start: Rect,
        gone: At,
        moved: bool,
        copied: bool,
    },
    /// The handle stays as far from the mouse as it was when that took hold of it.
    Handle {
        start: Annotation,
        handle: Handle,
        off: At,
    },
    /// A frame that chooses what it touches, along with what was chosen before.
    Pick {
        from: At,
        to: At,
        kept: Vec<u64>,
    },
}

struct Typing {
    id: u64,
    /// Whether the text was just added, so that leaving it empty takes it away without a trace.
    fresh: bool,
    input: Entity<TextInput>,
    _events: Subscription,
}

struct Mixing {
    palette: Entity<Palette>,
    /// The last color that was meant to stay.
    color: Option<Color>,
    _events: Subscription,
}

struct Choosing {
    fonts: Entity<Fonts>,
    /// The font there was before.
    from: Font,
    _events: Subscription,
}

pub struct Editor {
    pub base: Bitmap,
    pub document: Document,
    /// The part of the picture that will be left. Marks line up with it as well.
    pub area: Rect,
    tool: Option<Tool>,
    /// The tool of each button that was used last, by the first one on it.
    latest: HashMap<Tool, Tool>,
    looks: HashMap<Tool, Look>,
    chosen: Vec<u64>,
    drag: Option<Drag>,
    guides: Vec<Guide>,
    /// How near something has to be to line up with it.
    reach: f32,
    typing: Option<Typing>,
    mixing: Option<Mixing>,
    choosing: Option<Choosing>,
    /// Whether the next click takes a color from the picture.
    picking_color: bool,
    /// Whether a look is on its way, and the marks as they were are already kept.
    adjusting: bool,
    pointer: At,
    drawn: HashMap<u64, Drawn>,
    shade: Option<Shaded>,
    /// Whether a finger is used, which cannot aim as well as the mouse.
    pub by_finger: bool,
}

struct Drawn {
    item: Annotation,
    x: i32,
    y: i32,
    surface: Rc<Surface>,
}

/// What is dark around the spotlights, drawn once for all of them.
struct Shaded {
    of: Vec<Shape>,
    in_one: bool,
    strength: u8,
    plain: Rc<Vec<Rect>>,
    edges: Vec<(i32, i32, Rc<Surface>)>,
}

/// Everything needed to paint the marks once.
pub struct Picture {
    /// What lies under the shade of a spotlight, and what lies over it.
    under: Vec<(i32, i32, Rc<Surface>)>,
    over: Vec<(i32, i32, Rc<Surface>)>,
    shade: Option<(u8, Rc<Vec<Rect>>, Vec<(i32, i32, Rc<Surface>)>)>,
    frames: Vec<Rect>,
    handles: Vec<At>,
    guides: Vec<Guide>,
    picking: Option<Rect>,
    typing: Option<(Entity<TextInput>, At, f32, Font)>,
}

impl Editor {
    pub fn new(base: Bitmap, marks: Vec<Annotation>, settings: &Settings) -> Self {
        let known = |tool: Tool| Some((tool, *settings.looks.get(tool.id())?));
        Self {
            area: Rect::new(0., 0., base.width as f32, base.height as f32),
            base,
            document: Document::from_items(marks),
            tool: None,
            latest: HashMap::new(),
            looks: Tool::ALL.into_iter().filter_map(known).collect(),
            chosen: Vec::new(),
            drag: None,
            guides: Vec::new(),
            reach: 0.,
            typing: None,
            mixing: None,
            choosing: None,
            picking_color: false,
            adjusting: false,
            pointer: At::default(),
            drawn: HashMap::new(),
            shade: None,
            by_finger: false,
        }
    }

    pub fn has_chosen(&self) -> bool {
        !self.chosen.is_empty() && self.typing.is_none() && !self.is_passing()
    }

    /// Whether a mark is being drawn that is let go of right after, so it never looks chosen.
    fn is_passing(&self) -> bool {
        matches!(self.drag, Some(Drag::Draw { .. })) && !self.tool.is_some_and(Tool::keeps_chosen)
    }

    /// The mark that a click at a point takes hold of.
    fn mark_at(&self, at: At, reach: f32, keys: Modifiers) -> Option<u64> {
        let draws = self.tool.is_some_and(Tool::is_freehand) && !keys.alt;
        (!draws).then(|| self.document.hit(at, reach)).flatten()
    }

    pub fn remove_chosen<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        self.close_panels(cx);
        self.document.remove(&std::mem::take(&mut self.chosen));
        cx.notify();
    }

    pub fn duplicate_chosen<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        let off = COPY_OFF * self.base.scale;
        self.chosen = self.document.duplicate(&self.chosen, off, off);
        cx.notify();
    }

    pub fn reorder_chosen<H: EditorHost>(&mut self, order: Order, cx: &mut Context<H>) {
        self.document.reorder(&self.chosen, order);
        cx.notify();
    }

    /// Takes back the last step, or the last one taken back.
    pub fn step_back<H: EditorHost>(&mut self, redo: bool, cx: &mut Context<H>) {
        self.close_fonts(cx);
        self.chosen.clear();
        if redo {
            self.document.redo()
        } else {
            self.document.undo()
        };
        cx.notify();
    }

    pub fn tool(&self) -> Option<Tool> {
        self.tool
    }

    /// The tool a button of the toolbar stands for at the moment.
    pub fn tool_of(&self, group: &'static [Tool]) -> Tool {
        match self.tool {
            Some(tool) if group.contains(&tool) => tool,
            _ => self.latest.get(&group[0]).copied().unwrap_or(group[0]),
        }
    }

    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn is_picking_color(&self) -> bool {
        self.picking_color
    }

    /// The tool and the look the toolbar shows: those of the chosen mark, or else of the current
    /// tool.
    pub fn at_hand(&self) -> Option<(Tool, Look)> {
        let last = self.chosen.last();
        match last.and_then(|id| self.document.get(*id)) {
            Some(item) => Some((Tool::of(item), look_of(item, self.base.scale))),
            None => self.tool.map(|tool| (tool, self.look(tool))),
        }
    }

    /// Whether all chosen marks are of one kind, so that all of the look is for all of them.
    pub fn chosen_are_alike(&self) -> bool {
        let mut kinds = self.chosen.iter().filter_map(|id| self.document.get(*id));
        let first = kinds.next().map(Tool::of);
        kinds.all(|item| Some(Tool::of(item)) == first)
    }

    fn look(&self, tool: Tool) -> Look {
        let known = self.looks.get(&tool).copied();
        known.unwrap_or(tool.default_look())
    }

    pub fn set_tool<H: EditorHost>(
        &mut self,
        tool: Option<Tool>,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        self.close_panels(cx);
        self.finish_typing(window, cx);
        self.picking_color = false;
        self.chosen.clear();
        self.tool = tool;
        if let Some(tool) = tool {
            self.latest.insert(tool.group()[0], tool);
        }
        cx.notify();
    }

    /// Changes how a tool draws, and with it the chosen marks. While a value is still being
    /// looked for it is not `done`, and all of that is one step to undo.
    pub fn set_look<H: EditorHost>(&mut self, look: Look, done: bool, cx: &mut Context<H>) {
        let Some((tool, _)) = self.at_hand() else {
            return;
        };
        self.looks.insert(tool, look);
        if !self.adjusting {
            // What happens to a text while it is typed is one step with the typing.
            if self.typing.is_none() {
                self.document.checkpoint();
            }
            self.adjusting = true;
        }
        let scale = self.base.scale;
        for id in &self.chosen {
            self.document.edit(*id, |item| {
                let alike = Tool::of(item) == tool;
                put_on(item, &look, alike, scale);
            });
        }
        self.share_shade(tool, &look);
        if done {
            self.settle(tool, cx);
        }
        cx.notify();
    }

    /// A picture has one shade for all of its spotlights, chosen or not.
    fn share_shade(&mut self, tool: Tool, look: &Look) {
        if tool == Tool::Spotlight {
            self.document.shade(shade_of(look));
        }
    }

    /// Ends a change of the look, which is kept for the next time.
    fn settle<H: EditorHost>(&mut self, tool: Tool, cx: &mut Context<H>) {
        self.adjusting = false;
        if self.typing.is_none() {
            self.document.forget_unchanged();
        }
        let look = self.look(tool);
        Snipeek::update_settings(cx, |settings| {
            settings.looks.insert(tool.id().into(), look);
        });
    }

    /// Makes what is drawn next, or is chosen, larger or smaller.
    pub fn resize<H: EditorHost>(&mut self, larger: bool, cx: &mut Context<H>) -> bool {
        let Some((tool, look)) = self.at_hand().filter(|(tool, _)| tool.sizes().is_some()) else {
            return false;
        };
        let size = tool.next_size(look.size, larger);
        self.set_look(Look { size, ..look }, true, cx);
        true
    }

    /// The panel in which a color is mixed, while it is open.
    pub fn palette(&self) -> Option<&Entity<Palette>> {
        let mixing = self.mixing.as_ref().filter(|_| !self.picking_color)?;
        Some(&mixing.palette)
    }

    pub fn toggle_palette<H: EditorHost>(&mut self, window: &mut Window, cx: &mut Context<H>) {
        if self.mixing.is_some() {
            self.close_panels(cx);
            return;
        }
        self.close_panels(cx);
        let Some((tool, look)) = self.at_hand().filter(|(tool, _)| tool.has_color()) else {
            return;
        };
        let kept = Snipeek::get(cx).settings.colors.clone();
        let palette = cx.new(|cx| Palette::new(look.color, tool.has_opacity(), kept, cx));
        let events = cx.subscribe_in(
            &palette,
            window,
            |host, _, event, window, cx| match *event {
                PaletteEvent::Changed(color, done) => host.editor().set_color(color, done, cx),
                PaletteEvent::PickFromPicture => {
                    let focus = host.focus();
                    window.focus(&focus, cx);
                    host.editor().pick_color(cx);
                }
            },
        );
        self.mixing = Some(Mixing {
            palette,
            color: None,
            _events: events,
        });
        cx.notify();
    }

    fn set_color<H: EditorHost>(&mut self, color: Color, done: bool, cx: &mut Context<H>) {
        if let Some((_, look)) = self.at_hand() {
            self.set_look(Look { color, ..look }, done, cx);
        }
        if let Some(mixing) = self.mixing.as_mut().filter(|_| done) {
            mixing.color = Some(color);
        }
    }

    /// The panel in which a font is chosen, while it is open.
    pub fn fonts(&self) -> Option<&Entity<Fonts>> {
        self.choosing.as_ref().map(|choosing| &choosing.fonts)
    }

    /// Closes the fonts and keeps the one that was come to.
    fn close_fonts<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        let Some(choosing) = self.choosing.take() else {
            return;
        };
        if self.adjusting {
            self.settle(Tool::Text, cx);
        }
        let font = self.look(Tool::Text).font;
        if font != choosing.from && !font.is_usual() {
            Snipeek::update_settings(cx, |settings| {
                settings.fonts.retain(|other| *other != font);
                settings.fonts.insert(0, font);
                settings.fonts.truncate(fonts::KEPT);
            });
        }
        cx.notify();
    }

    pub fn close_panels<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        self.close_fonts(cx);
        self.close_palette(cx);
    }

    fn close_palette<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        if let Some(mixing) = self.mixing.take() {
            if let Some(color) = mixing.color {
                keep_color(color, cx);
            }
            cx.notify();
        }
    }

    /// Lets the next click choose the color of what it is on.
    fn pick_color<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        self.picking_color = true;
        cx.notify();
    }

    fn take_color<H: EditorHost>(&mut self, at: At, cx: &mut Context<H>) {
        self.picking_color = false;
        cx.notify();
        let Some([red, green, blue]) = self.color_at(at) else {
            return;
        };
        let Some((_, look)) = self.at_hand() else {
            return;
        };
        let color = [red, green, blue, look.color[3]];
        self.set_look(Look { color, ..look }, true, cx);
        if let Some(mixing) = &mut self.mixing {
            mixing.color = Some(color);
            mixing
                .palette
                .update(cx, |palette, cx| palette.set(color, cx));
        } else {
            keep_color(color, cx);
        }
    }

    /// The color of the picture itself, so that a mark drawn in it looks the same.
    fn color_at(&self, at: At) -> Option<[u8; 3]> {
        let inside = at.x >= 0. && at.y >= 0.;
        let [red, green, blue, _] = self
            .base
            .pixel(at.x as u32, at.y as u32)
            .filter(|_| inside)?;
        Some([red, green, blue])
    }

    /// Starts drawing, moving or typing at a point of the picture. Returns whether the editor
    /// has any use for the click.
    pub fn mouse_down<H: EditorHost>(
        &mut self,
        at: At,
        clicks: usize,
        keys: Modifiers,
        zoom: f32,
        window: &mut Window,
        cx: &mut Context<H>,
    ) -> bool {
        self.pointer = at;
        if self.picking_color {
            self.take_color(at, cx);
            return true;
        }
        self.close_panels(cx);
        let (reach, grip) = match self.by_finger {
            true => (8. / zoom, 22. / zoom),
            false => (5. / zoom, 8. / zoom),
        };
        self.reach = reach;
        if let Some(typing) = &self.typing {
            let (id, input) = (typing.id, typing.input.clone());
            if let Some(item) = self.document.get(id)
                && let Shape::Text {
                    at: origin,
                    text,
                    size,
                    font,
                    ..
                } = &item.shape
                && item.hit(at, reach)
            {
                let (x, y) = (at.x - origin.x, at.y - origin.y);
                let index = text::index_at(text, *size, *font, x, y);
                input.update(cx, |input, cx| input.put_caret(index, false, cx));
                // The click would give the keyboard to the picture.
                window.focus(&input.focus_handle(cx), cx);
                window.prevent_default();
                return true;
            }
            self.finish_typing(window, cx);
            // The click that ends a text does not start another one.
            return true;
        }
        if let [id] = self.chosen[..]
            && let Some(item) = self.document.get(id)
            && let Some((handle, place)) = item
                .handles()
                .into_iter()
                .filter(|(_, place)| place.distance(at) <= grip)
                .min_by(|(_, a), (_, b)| a.distance(at).total_cmp(&b.distance(at)))
        {
            let off = At::new(place.x - at.x, place.y - at.y);
            let start = item.clone();
            self.document.checkpoint();
            self.drag = Some(Drag::Handle { start, handle, off });
            return true;
        }
        if let Some(id) = self.mark_at(at, reach, keys) {
            self.take_hold(id, at, clicks, keys, window, cx);
            return true;
        }
        let had_chosen = !self.chosen.is_empty();
        if self.tool == Some(Tool::Select) {
            if !keys.shift {
                self.chosen.clear();
            }
            self.drag = Some(Drag::Pick {
                from: at,
                to: at,
                kept: self.chosen.clone(),
            });
            cx.notify();
            return true;
        }
        self.chosen.clear();
        cx.notify();
        let Some(tool) = self.tool else {
            return had_chosen;
        };
        let look = self.look(tool);
        let id = self.document.add(self.shape(tool, look.size, at), {
            Style {
                color: look.color,
                width: match tool {
                    Tool::Magnifier => 2.,
                    Tool::Text | Tool::Step | Tool::Mosaic | Tool::Blur | Tool::Spotlight => 0.,
                    _ => look.size,
                } * self.base.scale,
                ..Style::default()
            }
        });
        let scale = self.base.scale;
        self.document
            .edit(id, |item| put_on(item, &look, true, scale));
        self.share_shade(tool, &look);
        self.chosen = vec![id];
        if tool == Tool::Text {
            self.type_into(id, true, window, cx);
        } else {
            self.drag = Some(Drag::Draw { from: at });
        }
        true
    }

    /// Chooses the mark under the mouse, which may then be moved or typed into.
    fn take_hold<H: EditorHost>(
        &mut self,
        id: u64,
        at: At,
        clicks: usize,
        keys: Modifiers,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        cx.notify();
        let is_text = self
            .document
            .get(id)
            .is_some_and(|item| matches!(item.shape, Shape::Text { .. }));
        if is_text && !keys.shift && (clicks > 1 || self.tool == Some(Tool::Text)) {
            self.document.checkpoint();
            self.type_into(id, false, window, cx);
            return;
        }
        if keys.shift {
            // One more, or one less.
            match self.chosen.iter().position(|other| *other == id) {
                Some(index) => drop(self.chosen.remove(index)),
                None => self.chosen.push(id),
            }
            return;
        }
        if !self.chosen.contains(&id) {
            self.chosen = vec![id];
        }
        let mut id = id;
        if keys.alt {
            // Which of the copies is the one of the mark under the mouse.
            let items = self.document.items().iter().map(|item| item.id);
            let index = items
                .filter(|other| self.chosen.contains(other))
                .position(|other| other == id);
            self.chosen = self.document.duplicate(&self.chosen, 0., 0.);
            id = index
                .and_then(|index| self.chosen.get(index).copied())
                .unwrap_or(id);
        } else {
            self.document.checkpoint();
        }
        let frames = self.chosen.iter().filter_map(|id| self.document.get(*id));
        let start = frames
            .map(Annotation::frame)
            .reduce(|a, b| snipeek_core::annotation::union(&a, &b))
            .unwrap_or_default();
        self.drag = Some(Drag::Move {
            id,
            from: at,
            start,
            gone: At::default(),
            moved: false,
            copied: keys.alt,
        });
    }

    /// A mark of a tool as it starts at a point.
    fn shape(&self, tool: Tool, size: f32, at: At) -> Shape {
        let scale = self.base.scale;
        let size = size * scale;
        let rect = Rect::new(at.x, at.y, 0., 0.);
        match tool {
            Tool::Rectangle => Shape::Rectangle {
                rect,
                radius: 2. * scale,
            },
            Tool::Ellipse => Shape::Ellipse { rect },
            Tool::Arrow => Shape::Arrow {
                from: at,
                to: at,
                bend: 0.,
            },
            Tool::Line => Shape::Line {
                from: at,
                to: at,
                bend: 0.,
            },
            Tool::Pen => Shape::Pen { points: vec![at] },
            Tool::Highlighter => Shape::Highlighter { points: vec![at] },
            Tool::Text => Shape::Text {
                at: At::new(at.x, at.y - size * text::LINE_HEIGHT / 2.),
                text: String::new(),
                size,
                background: false,
                font: Font::default(),
            },
            Tool::Step => Shape::Step {
                at,
                number: self.document.next_step(),
                size,
            },
            Tool::Mosaic => Shape::Mosaic { rect, block: size },
            Tool::Blur => Shape::Blur { rect, radius: size },
            Tool::Magnifier => Shape::Magnifier {
                source: at,
                lens: at,
                radius: size,
                zoom: 2.5,
            },
            Tool::Spotlight | Tool::Select => Shape::Spotlight {
                rect,
                form: Form::default(),
                shade: USUAL_SHADE,
            },
        }
    }

    /// How far something has to go to line up with a mark that is not chosen, or with the picture.
    fn line_up(&mut self, moving: &Rect, axes: (bool, bool), keys: Modifiers) -> At {
        self.guides.clear();
        if keys.platform {
            return At::default();
        }
        let others = self.document.items().iter();
        let others: Vec<Rect> = others
            .filter(|item| !self.chosen.contains(&item.id))
            .map(Annotation::frame)
            .chain([self.area])
            .collect();
        let found = snap(moving, &others, self.reach, axes);
        self.guides = found.guides;
        At::new(found.dx, found.dy)
    }

    /// The point itself, or one near to it that lines up.
    fn line_up_point(&mut self, at: At, axes: (bool, bool), keys: Modifiers) -> At {
        let by = self.line_up(&Rect::new(at.x, at.y, 0., 0.), axes, keys);
        At::new(at.x + by.x, at.y + by.y)
    }

    pub fn mouse_move<H: EditorHost>(&mut self, at: At, keys: Modifiers, cx: &mut Context<H>) {
        self.pointer = at;
        if self.picking_color {
            cx.notify();
        }
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        match &mut drag {
            Drag::Move {
                from,
                start,
                gone,
                moved,
                ..
            } => {
                *moved |= from.distance(at) > self.reach * 0.5;
                if *moved {
                    let (mut dx, mut dy) = (at.x - from.x, at.y - from.y);
                    let mut axes = (true, true);
                    if keys.shift {
                        // Straight along or straight up and down.
                        axes = (dx.abs() >= dy.abs(), dx.abs() < dy.abs());
                        (dx, dy) = if axes.0 { (dx, 0.) } else { (0., dy) };
                    }
                    let by = self.line_up(&start.translate(dx, dy), axes, keys);
                    let to = At::new(dx + by.x, dy + by.y);
                    let (dx, dy) = (to.x - gone.x, to.y - gone.y);
                    *gone = to;
                    for id in &self.chosen {
                        self.document.edit(*id, |item| item.translate(dx, dy));
                    }
                }
            }
            Drag::Handle { start, handle, off } => {
                let to = At::new(at.x + off.x, at.y + off.y);
                let mut item = start.clone();
                self.drag_handle(&mut item, *handle, to, keys);
                self.document.edit(start.id, |old| *old = item);
            }
            Drag::Draw { from } => self.draw_on(*from, at, keys),
            Drag::Pick { from, to, kept } => {
                *to = at;
                let area = Rect::from_corners(*from, at);
                let picked = self.document.pick(&area).into_iter();
                let new = picked.filter(|id| !kept.contains(id));
                self.chosen = kept.iter().copied().chain(new).collect();
            }
        }
        self.drag = Some(drag);
        cx.notify();
    }

    fn drag_handle(&mut self, item: &mut Annotation, handle: Handle, to: At, keys: Modifiers) {
        match &mut item.shape {
            Shape::Line { from, to: end, .. } | Shape::Arrow { from, to: end, .. } => {
                self.guides.clear();
                let other = if handle == Handle::From { *end } else { *from };
                let to = match keys.shift && handle != Handle::Middle {
                    true => straight(other, to),
                    false => to,
                };
                item.drag_handle(handle, to);
            }
            Shape::Magnifier { .. } => item.drag_handle(handle, to),
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. }
                if keys.shift && !rect.is_empty() =>
            {
                self.guides.clear();
                let (ratio, everywhere) =
                    (rect.width / rect.height, Rect::new(-1e5, -1e5, 2e5, 2e5));
                *rect = handle.resize_in_ratio(rect, to, ratio, &everywhere);
            }
            _ => {
                let to = self.line_up_point(to, handle.moves(), keys);
                item.drag_handle(handle, to);
            }
        }
    }

    /// Carries on with the mark that is being drawn.
    fn draw_on(&mut self, from: At, at: At, keys: Modifiers) {
        let Some((id, item)) = self
            .chosen
            .first()
            .and_then(|id| Some((*id, self.document.get(*id)?.clone())))
        else {
            return;
        };
        let mut item = item;
        match &mut item.shape {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. } => {
                let to = if keys.shift {
                    self.guides.clear();
                    square(from, at)
                } else {
                    self.line_up_point(at, (true, true), keys)
                };
                *rect = Rect::from_corners(from, to);
            }
            Shape::Line { to, .. } | Shape::Arrow { to, .. } => {
                *to = if keys.shift { straight(from, at) } else { at };
            }
            Shape::Pen { points } | Shape::Highlighter { points } => {
                if keys.shift {
                    points.truncate(1);
                    points.push(straight(from, at));
                } else if points.last().is_none_or(|last| last.distance(at) >= 1.5) {
                    points.push(at);
                }
            }
            Shape::Step { at: place, .. } => *place = self.line_up_point(at, (true, true), keys),
            Shape::Magnifier { lens, .. } => *lens = at,
            Shape::Text { .. } => {}
        }
        self.document.edit(id, |old| *old = item);
    }

    /// Ends a drag as if it had never begun.
    pub fn give_up<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        self.guides.clear();
        match self.drag.take() {
            None => return,
            Some(Drag::Pick { kept, .. }) => self.chosen = kept,
            Some(Drag::Handle { .. } | Drag::Move { copied: false, .. }) => self.document.discard(),
            Some(Drag::Draw { .. } | Drag::Move { .. }) => {
                self.document.discard();
                self.chosen.clear();
            }
        }
        cx.notify();
    }

    pub fn mouse_up<H: EditorHost>(&mut self, cx: &mut Context<H>) {
        self.guides.clear();
        match self.drag.take() {
            None => return,
            Some(Drag::Draw { .. }) => {
                if self.finish_drawing() {
                    self.document.discard();
                    self.chosen.clear();
                }
                // The next stroke begins at once, without first letting go of this one.
                if !self.tool.is_some_and(Tool::keeps_chosen) {
                    self.chosen.clear();
                }
            }
            Some(Drag::Move {
                copied: true,
                moved: false,
                ..
            }) => {
                // A copy in the same place would only be in the way.
                self.document.discard();
                self.chosen.clear();
            }
            Some(Drag::Move { id, moved, .. }) => {
                if !moved {
                    self.chosen = vec![id];
                }
                self.document.forget_unchanged();
            }
            Some(Drag::Handle { .. }) => self.document.forget_unchanged(),
            Some(Drag::Pick { .. }) => {}
        }
        cx.notify();
    }

    /// Puts the mark that was drawn in order. Returns whether there is too little of it to keep.
    fn finish_drawing(&mut self) -> bool {
        let small = 3. * self.base.scale;
        let mut empty = false;
        let Some(id) = self.chosen.first() else {
            return false;
        };
        self.document.edit(*id, |item| match &mut item.shape {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. } => empty = rect.width < small && rect.height < small,
            Shape::Line { from, to, .. } | Shape::Arrow { from, to, .. } => {
                empty = from.distance(*to) < small
            }
            Shape::Magnifier {
                source,
                lens,
                radius,
                ..
            } if source.distance(*lens) < small => {
                // A click alone still gives a lens that does not hide its source.
                *lens = At::new(source.x + *radius * 1.6, source.y - *radius * 1.2);
            }
            _ => {}
        });
        empty
    }

    /// Handles the keys that change marks. Returns whether the key was one of them.
    pub fn key_down<H: EditorHost>(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<H>,
    ) -> bool {
        if self.typing.is_some() {
            return false;
        }
        let (name, keys) = (key.key.as_str(), key.modifiers);
        let has_chosen = !self.chosen.is_empty();
        if keys.platform {
            match name {
                "z" => self.step_back(keys.shift, cx),
                "d" if has_chosen => self.duplicate_chosen(cx),
                "a" if self.tool.is_some() && !self.document.items().is_empty() => {
                    self.chosen = self.document.items().iter().map(|item| item.id).collect();
                    cx.notify();
                }
                "]" if has_chosen => self.reorder_chosen(Order::Forward, cx),
                "[" if has_chosen => self.reorder_chosen(Order::Backward, cx),
                _ => return false,
            }
            return true;
        }
        if keys.control || keys.alt {
            return false;
        }
        if name == "escape" {
            // One thing after the other, the last one first.
            if self.picking_color {
                self.picking_color = false;
            } else if self.mixing.is_some() || self.choosing.is_some() {
                self.close_panels(cx);
            } else if has_chosen {
                self.chosen.clear();
            } else if self.tool.is_some() {
                self.set_tool(None, window, cx);
            } else {
                return false;
            }
            cx.notify();
            return true;
        }
        if has_chosen {
            let step = if keys.shift { 10. } else { 1. };
            let by = match name {
                "backspace" | "delete" => {
                    self.remove_chosen(cx);
                    return true;
                }
                "]" => {
                    self.reorder_chosen(Order::Front, cx);
                    return true;
                }
                "[" => {
                    self.reorder_chosen(Order::Back, cx);
                    return true;
                }
                "left" => Some((-step, 0.)),
                "right" => Some((step, 0.)),
                "up" => Some((0., -step)),
                "down" => Some((0., step)),
                _ => None,
            };
            if let Some((dx, dy)) = by {
                self.document.checkpoint();
                for id in &self.chosen {
                    self.document.edit(*id, |item| item.translate(dx, dy));
                }
                cx.notify();
                return true;
            }
        }
        match name {
            "-" => return self.resize(false, cx),
            "=" | "+" => return self.resize(true, cx),
            "i" if self.at_hand().is_some_and(|(tool, _)| tool.has_color()) => {
                if self.picking_color {
                    self.picking_color = false;
                } else {
                    self.pick_color(cx);
                }
                cx.notify();
                return true;
            }
            _ => {}
        }
        if let Some(tool) = Tool::ALL.into_iter().find(|tool| tool.key() == name) {
            let tool = (self.tool != Some(tool)).then_some(tool);
            self.set_tool(tool, window, cx);
            return true;
        }
        false
    }

    fn type_into<H: EditorHost>(
        &mut self,
        id: u64,
        fresh: bool,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        let Some(Shape::Text { text, .. }) = self.document.get(id).map(|item| &item.shape) else {
            return;
        };
        let text = text.clone();
        let input = cx.new(|cx| TextInput::new(text, cx).with_lines());
        let events = cx.subscribe_in(&input, window, move |host, input, event, window, cx| {
            match event {
                TextEvent::Changed => {
                    let typed = input.read(cx).text().to_owned();
                    host.editor().document.edit(id, |item| {
                        if let Shape::Text { text, .. } = &mut item.shape {
                            *text = typed;
                        }
                    });
                }
                TextEvent::Submitted | TextEvent::Cancelled => {
                    let focus = host.focus();
                    host.editor().finish_typing(window, cx);
                    window.focus(&focus, cx);
                }
            }
            cx.notify();
        });
        window.focus(&input.focus_handle(cx), cx);
        // The click that starts a text would give the keyboard back to the picture.
        window.prevent_default();
        self.chosen = vec![id];
        self.typing = Some(Typing {
            id,
            fresh,
            input,
            _events: events,
        });
    }

    pub fn finish_typing<H: EditorHost>(&mut self, _: &mut Window, cx: &mut Context<H>) {
        let Some(typing) = self.typing.take() else {
            return;
        };
        let empty = matches!(
            self.document.get(typing.id).map(|item| &item.shape),
            Some(Shape::Text { text, .. }) if text.trim().is_empty()
        );
        if empty && typing.fresh {
            self.document.discard();
        } else if empty {
            // The checkpoint made before typing holds the text as it was.
            self.document.discard();
            self.document.remove(&[typing.id]);
        } else {
            self.document.forget_unchanged();
        }
        self.chosen.clear();
        cx.notify();
    }

    /// Takes the keys for the text being typed. The host adds it to its own elements.
    pub fn keyboard(&self, cx: &App) -> Option<Div> {
        let input = self.typing.as_ref()?.input.clone();
        let focus = input.focus_handle(cx);
        Some(
            div()
                .absolute()
                .size(px(0.))
                .track_focus(&focus)
                .on_key_down(move |event, window, cx| {
                    input.update(cx, |input, cx| input.key_down(event, window, cx));
                }),
        )
    }

    /// Draws the marks that have changed, on a picture whose pixels are `zoom` points wide. Call once
    /// for each frame.
    pub fn picture(&mut self, zoom: f32, window: &mut Window, cx: &mut App) -> Picture {
        let items = self.document.items();
        self.drawn.retain(|id, drawn| {
            let keep = items.iter().any(|item| item.id == *id);
            if !keep {
                drawn.surface.release(window, cx);
            }
            keep
        });
        let (mut under, mut over) = (Vec::new(), Vec::new());
        for item in items {
            if self
                .drawn
                .get(&item.id)
                .is_none_or(|drawn| drawn.item != *item)
            {
                if let Some(old) = self.drawn.remove(&item.id) {
                    old.surface.release(window, cx);
                }
                if let Some(sprite) = render::sprite(&self.base, item) {
                    let surface = Rc::new(Surface::new(&sprite.image));
                    let (x, y) = (sprite.x, sprite.y);
                    self.drawn.insert(
                        item.id,
                        Drawn {
                            item: item.clone(),
                            x,
                            y,
                            surface,
                        },
                    );
                }
            }
            if let Some(drawn) = self.drawn.get(&item.id) {
                let layers = if item.shape.covers() {
                    &mut under
                } else {
                    &mut over
                };
                layers.push((drawn.x, drawn.y, drawn.surface.clone()));
            }
        }
        let spotlights = render::spotlights(self.document.items());
        let in_one = (zoom * window.scale_factor() - 1.).abs() > 0.001;
        let is_drawn = match &self.shade {
            Some(shade) => shade.of == spotlights && shade.in_one == in_one,
            None => spotlights.is_empty(),
        };
        if !is_drawn {
            self.drop_shade(window, cx);
            self.shade = render::shade(&self.base, &spotlights, in_one).map(|shade| Shaded {
                of: spotlights,
                in_one,
                strength: shade.strength,
                plain: Rc::new(shade.plain),
                edges: shade
                    .edges
                    .iter()
                    .map(|edge| (edge.x, edge.y, Rc::new(Surface::new(&edge.image))))
                    .collect(),
            });
        }
        let passing = self.is_passing();
        let chosen = || {
            let shown = self.chosen.iter().filter(|_| !passing);
            shown.filter_map(|id| self.document.get(*id))
        };
        let is_line =
            |item: &Annotation| matches!(item.shape, Shape::Line { .. } | Shape::Arrow { .. });
        // A line is told by its handles, but several marks at once have none.
        let alone = self.chosen.len() == 1;
        let handles: Vec<At> = chosen()
            .filter(|_| alone)
            .flat_map(Annotation::handles)
            .map(|(_, place)| place)
            .collect();
        let frames = chosen()
            .filter(|item| !alone || !is_line(item))
            .map(Annotation::bounds)
            .collect();
        let picking = match &self.drag {
            Some(Drag::Pick { from, to, .. }) => Some(Rect::from_corners(*from, *to)),
            _ => None,
        };
        let typing =
            self.typing
                .as_ref()
                .and_then(|typing| match &self.document.get(typing.id)?.shape {
                    Shape::Text { at, size, font, .. } => {
                        Some((typing.input.clone(), *at, *size, *font))
                    }
                    _ => None,
                });
        Picture {
            under,
            over,
            shade: self
                .shade
                .as_ref()
                .map(|shade| (shade.strength, shade.plain.clone(), shade.edges.clone())),
            frames,
            handles,
            guides: self.guides.clone(),
            picking,
            typing,
        }
    }

    /// The pixels under the mouse while a color is being taken from the picture, which lies at
    /// `origin` in a window of the given size.
    pub fn loupe(
        &self,
        origin: Point<Pixels>,
        zoom: f32,
        room: Size<Pixels>,
        cx: &App,
    ) -> Option<Div> {
        if !self.picking_color {
            return None;
        }
        const AWAY: f32 = 18.;
        let color = self.color_at(self.pointer)?;
        let (width, height) = (LOUPE.0 as f32 * LOUPE_CELL, LOUPE.1 as f32 * LOUPE_CELL);
        let mouse = place(
            &Rect::new(self.pointer.x, self.pointer.y, 0., 0.),
            origin,
            zoom,
        )
        .origin;
        // On whichever side of the mouse there is room.
        let beside = |at: Pixels, length: f32, room: Pixels| match at + px(AWAY + length) > room {
            true => (at - px(AWAY + length)).max(px(0.)),
            false => at + px(AWAY),
        };
        let swatch = div()
            .size(px(10.))
            .rounded(px(2.))
            .bg(crate::toolbar::rgb_of([color[0], color[1], color[2], 255]));
        let value = div()
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .child(swatch)
            .child(ColorFormat::Hex.write(color));
        let cells = loupe::cells(&self.base, self.pointer, LOUPE, LOUPE_CELL);
        Some(
            ui::panel(cx)
                .absolute()
                .left(beside(mouse.x, width + 2., room.width))
                .top(beside(mouse.y, height + 26., room.height))
                .w(px(width + 2.))
                .overflow_hidden()
                .child(cells.w(px(width)).h(px(height)))
                .child(value),
        )
    }

    pub fn release(&mut self, window: &mut Window, cx: &mut App) {
        for (_, drawn) in self.drawn.drain() {
            drawn.surface.release(window, cx);
        }
        self.drop_shade(window, cx);
    }

    fn drop_shade(&mut self, window: &mut Window, cx: &mut App) {
        for (_, _, surface) in self.shade.take().into_iter().flat_map(|shade| shade.edges) {
            surface.release(window, cx);
        }
    }
}

impl Picture {
    /// Paints the marks inside `clip`, a part of the picture that lies at `origin`.
    pub fn paint(
        self,
        clip: Rect,
        origin: Point<Pixels>,
        zoom: f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mask = ContentMask {
            bounds: place(&clip, origin, zoom),
        };
        let layer = |(x, y, surface): &(i32, i32, Rc<Surface>), window: &mut Window| {
            let at = point(
                origin.x + px(*x as f32 * zoom),
                origin.y + px(*y as f32 * zoom),
            );
            surface.paint(at, zoom, window);
        };
        window.with_content_mask(Some(mask), |window| {
            self.under.iter().for_each(|part| layer(part, window));
            if let Some((strength, plain, edges)) = &self.shade {
                let dark = rgba(u32::from(*strength));
                for part in plain.iter() {
                    let bounds = place_whole(part, origin, zoom, window);
                    window.paint_quad(fill(bounds, dark));
                }
                for (x, y, surface) in edges {
                    surface.paint_part((*x as f32, *y as f32), origin, zoom, window);
                }
            }
            self.over.iter().for_each(|part| layer(part, window));
        });
        if let Some((input, at, size, font)) = self.typing {
            paint_typing(&input, at, (size, font), origin, zoom, window, cx);
            return;
        }
        for frame in &self.frames {
            paint_frame(place(frame, origin, zoom), window);
        }
        if let Some(picking) = self.picking {
            let bounds = place(&picking, origin, zoom);
            let inside = Rgba {
                a: 0.14,
                ..theme::FRAME
            };
            window.paint_quad(fill(bounds, inside));
            window.paint_quad(gpui::outline(bounds, theme::FRAME, BorderStyle::Solid));
        }
        for guide in &self.guides {
            let line = Rect::from_corners(guide.from, guide.to);
            let mut bounds = place(&line, origin, zoom);
            bounds.size.width = bounds.size.width.max(px(1.));
            bounds.size.height = bounds.size.height.max(px(1.));
            window.paint_quad(fill(bounds, theme::FRAME));
        }
        for handle in self.handles {
            paint_handle(
                place(&Rect::new(handle.x, handle.y, 0., 0.), origin, zoom).origin,
                window,
            );
        }
    }
}

/// The caret, the selection and the part an input method is composing, over the drawn text.
fn paint_typing(
    input: &Entity<TextInput>,
    at: At,
    (size, font): (f32, Font),
    origin: Point<Pixels>,
    zoom: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let state = input.read(cx);
    let (content, head) = (state.text().to_owned(), state.head());
    let (selection, marked) = (state.selection(), state.marked());
    let line = size * text::LINE_HEIGHT;
    let spot = |index: usize| {
        let (x, y) = text::caret(&content, size, font, index);
        (at.x + x, at.y + y)
    };
    // One stretch for each line a range runs through.
    let stretches = |from: usize, to: usize| {
        let mut parts = Vec::new();
        let mut start = from;
        while start < to {
            let end = content[start..to]
                .find('\n')
                .map_or(to, |next| start + next);
            let ((x, y), (right, _)) = (spot(start), spot(end));
            parts.push(Rect::new(x, y, (right - x).max(1.), line));
            start = end + 1;
        }
        parts
    };
    for part in stretches(selection.start, selection.end) {
        window.paint_quad(fill(place(&part, origin, zoom), rgba(0x2563eb40)));
    }
    if let Some(marked) = marked {
        for part in stretches(marked.start, marked.end) {
            let bounds = place(&part, origin, zoom);
            let under = Bounds::new(
                point(bounds.left(), bounds.bottom() - px(2.)),
                gpui::size(bounds.size.width, px(1.)),
            );
            window.paint_quad(fill(under, rgba(0x2563ebff)));
        }
    }
    let (width, height) = text::measure(&content, size, font);
    let box_ = Rect::new(at.x, at.y, width.max(size * 0.5), height);
    let mut around = place(&box_, origin, zoom);
    around.origin.x -= px(5.);
    around.size.width += px(10.);
    paint_frame(around, window);
    let (x, y) = spot(head);
    let mut caret = place(&Rect::new(x, y + line * 0.1, 0., line * 0.8), origin, zoom);
    caret.size.width = px(1.5);
    window.paint_quad(fill(caret, rgba(0x2563ebff)));
    TextInput::listen(input, caret, window, cx);
}

/// A thin frame that shows on dark and on light pictures.
pub fn paint_frame(bounds: Bounds<Pixels>, window: &mut Window) {
    let line = |by: f32, color: u32| {
        let bounds = Bounds::new(
            point(bounds.left() - px(by), bounds.top() - px(by)),
            size(
                bounds.size.width + px(by * 2.),
                bounds.size.height + px(by * 2.),
            ),
        );
        quad(
            bounds,
            px(0.),
            gpui::transparent_black(),
            px(1.),
            rgba(color),
            BorderStyle::Solid,
        )
    };
    window.paint_quad(line(1., 0x00000066));
    window.paint_quad(line(0., 0xffffffff));
}

fn paint_handle(at: Point<Pixels>, window: &mut Window) {
    let bounds = Bounds::new(point(at.x - px(4.), at.y - px(4.)), size(px(8.), px(8.)));
    window.paint_quad(quad(
        bounds,
        px(4.),
        rgba(0xffffffff),
        px(1.),
        rgba(0x18181bff),
        BorderStyle::Solid,
    ));
}

/// Opens the fonts for the text at hand, or closes them.
pub fn toggle_fonts<H: EditorHost>(host: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let editor = host.editor();
    let is_open = editor.choosing.is_some();
    editor.close_panels(cx);
    if is_open {
        give_keyboard_back(host, window, cx);
        return;
    }
    let Some((_, look)) = editor.at_hand().filter(|(tool, _)| tool.has_font()) else {
        return;
    };
    let kept = Snipeek::get(cx).settings.fonts.clone();
    let fonts = cx.new(|cx| Fonts::new(look.font, kept, cx));
    let events = cx.subscribe_in(&fonts, window, |host, _, event, window, cx| {
        let editor = host.editor();
        // It stays open and may go on to the next, so all of that is one step to undo.
        if let FontsEvent::Changed(font, _) = *event
            && let Some((_, look)) = editor.at_hand()
        {
            editor.set_look(Look { font, ..look }, false, cx);
        }
        if !matches!(event, FontsEvent::Changed(_, false)) {
            editor.close_fonts(cx);
            give_keyboard_back(host, window, cx);
        }
    });
    window.focus(&fonts.focus_handle(cx), cx);
    host.editor().choosing = Some(Choosing {
        fonts,
        from: look.font,
        _events: events,
    });
    cx.notify();
}

/// Lets the keyboard go on with the text that is typed, or else with the picture.
fn give_keyboard_back<H: EditorHost>(host: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let typing = host.editor().typing.as_ref();
    let focus = typing.map(|typing| typing.input.focus_handle(cx));
    let focus = focus.unwrap_or_else(|| host.focus());
    window.focus(&focus, cx);
}

/// Puts a color in front of those that were mixed before, unless it is always at hand.
fn keep_color(color: Color, cx: &mut App) {
    if COLORS.contains(&color) {
        return;
    }
    Snipeek::update_settings(cx, |settings| {
        settings.colors.retain(|other| *other != color);
        settings.colors.insert(0, color);
        settings.colors.truncate(KEPT);
    });
}

fn square(from: At, to: At) -> At {
    let side = (to.x - from.x).abs().max((to.y - from.y).abs());
    At::new(
        from.x + side.copysign(to.x - from.x),
        from.y + side.copysign(to.y - from.y),
    )
}

/// The end of a line turned to the nearest eighth of a circle.
fn straight(from: At, to: At) -> At {
    let step = std::f32::consts::FRAC_PI_4;
    let angle = ((to.y - from.y).atan2(to.x - from.x) / step).round() * step;
    let length = from.distance(to);
    At::new(from.x + length * angle.cos(), from.y + length * angle.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strokes_cross_without_taking_hold_of_each_other() {
        let base = Bitmap::new(100, 100, 1., vec![255; 100 * 100 * 4]).unwrap();
        let mut editor = Editor::new(base, Vec::new(), &Settings::default());
        let points = vec![At::new(10., 50.), At::new(90., 50.)];
        let id = editor.document.add(Shape::Pen { points }, Style::default());
        let (on, plain) = (At::new(50., 50.), Modifiers::default());
        for (tool, found) in [
            (Tool::Pen, None),
            (Tool::Highlighter, None),
            (Tool::Select, Some(id)),
            (Tool::Rectangle, Some(id)),
        ] {
            editor.tool = Some(tool);
            assert_eq!(editor.mark_at(on, 5., plain), found, "{tool:?}");
            // A copy is dragged off with any tool.
            assert_eq!(editor.mark_at(on, 5., Modifiers::alt()), Some(id));
        }
    }

    #[test]
    fn a_stroke_never_looks_chosen_while_it_is_drawn() {
        let base = Bitmap::new(100, 100, 1., vec![255; 100 * 100 * 4]).unwrap();
        let mut editor = Editor::new(base, Vec::new(), &Settings::default());
        editor.chosen = vec![1];
        for (tool, chosen) in [(Tool::Pen, false), (Tool::Rectangle, true)] {
            editor.tool = Some(tool);
            editor.drag = Some(Drag::Draw {
                from: At::default(),
            });
            assert_eq!(editor.has_chosen(), chosen, "{tool:?}");
        }
    }

    #[test]
    fn shift_keeps_lines_straight_and_boxes_square() {
        let to = straight(At::new(0., 0.), At::new(100., 8.));
        assert!((to.y).abs() < 0.001 && to.x > 100.);
        let to = straight(At::new(0., 0.), At::new(-50., 47.));
        assert!((to.x + to.y).abs() < 0.001);
        assert_eq!(
            square(At::new(10., 10.), At::new(30., 5.)),
            At::new(30., -10.)
        );
    }
}

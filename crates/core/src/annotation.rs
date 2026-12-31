//! Marks drawn over an image. They stay editable: the image under them never changes.

use serde::{Deserialize, Serialize};

use crate::text::{self, Font};
use crate::{Point, Rect};

pub type Color = [u8; 4];

/// How a line is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

impl Dash {
    pub fn next(self) -> Self {
        match self {
            Self::Solid => Self::Dashed,
            Self::Dashed => Self::Dotted,
            Self::Dotted => Self::Solid,
        }
    }
}

/// The outline of a spotlight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    #[default]
    Rectangle,
    Rounded,
    Ellipse,
}

/// How dark it gets around spotlights that do not say it, which all once were.
pub const USUAL_SHADE: u8 = 140;

fn usual_shade() -> u8 {
    USUAL_SHADE
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Style {
    /// Its last part is how opaque the whole mark is.
    pub color: Color,
    /// Thickness of lines, in image pixels.
    pub width: f32,
    pub filled: bool,
    #[serde(default)]
    pub dash: Dash,
    /// Whether an arrow has a head at its tail as well.
    #[serde(default)]
    pub double: bool,
}

/// How the next mark of a tool will look.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub color: Color,
    /// The thickness of a line, the height of a text and the like, in points.
    pub size: f32,
    #[serde(default)]
    pub filled: bool,
    #[serde(default)]
    pub dash: Dash,
    #[serde(default)]
    pub double: bool,
    #[serde(default, skip_serializing_if = "Font::is_usual")]
    pub font: Font,
    #[serde(default)]
    pub form: Form,
}

/// What a mark looks like and where it is, in image pixels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    Rectangle {
        rect: Rect,
        radius: f32,
    },
    Ellipse {
        rect: Rect,
    },
    Line {
        from: Point,
        to: Point,
        /// How far the middle lies to the side, as a part of the length.
        #[serde(default)]
        bend: f32,
    },
    Arrow {
        from: Point,
        to: Point,
        #[serde(default)]
        bend: f32,
    },
    Pen {
        points: Vec<Point>,
    },
    Highlighter {
        points: Vec<Point>,
    },
    Text {
        at: Point,
        text: String,
        size: f32,
        background: bool,
        #[serde(default, skip_serializing_if = "Font::is_usual")]
        font: Font,
    },
    Step {
        at: Point,
        number: u32,
        size: f32,
    },
    Mosaic {
        rect: Rect,
        block: f32,
    },
    Blur {
        rect: Rect,
        radius: f32,
    },
    /// Shows what is around `source` enlarged in a round lens at `lens`.
    Magnifier {
        source: Point,
        lens: Point,
        radius: f32,
        zoom: f32,
    },
    /// Darkens everything outside all spotlights.
    Spotlight {
        rect: Rect,
        #[serde(default)]
        form: Form,
        /// How dark it gets, from 0 to 255. One picture has one shade, the darkest of all.
        #[serde(default = "usual_shade")]
        shade: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub shape: Shape,
    pub style: Style,
}

/// A point of a mark that can be dragged to reshape it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    From,
    To,
    Middle,
}

impl Handle {
    pub const CORNERS_AND_SIDES: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    /// Where the handle sits on a rectangle.
    pub fn position(self, rect: &Rect) -> Point {
        let (left, center, right) = (rect.x, rect.x + rect.width / 2., rect.right());
        let (top, middle, bottom) = (rect.y, rect.y + rect.height / 2., rect.bottom());
        match self {
            Self::TopLeft | Self::From => Point::new(left, top),
            Self::Top => Point::new(center, top),
            Self::TopRight => Point::new(right, top),
            Self::Right => Point::new(right, middle),
            Self::BottomRight | Self::To => Point::new(right, bottom),
            Self::Bottom => Point::new(center, bottom),
            Self::BottomLeft => Point::new(left, bottom),
            Self::Left => Point::new(left, middle),
            Self::Middle => Point::new(center, middle),
        }
    }

    /// Whether dragging the handle moves an upright side, and whether it moves a level one.
    pub fn moves(self) -> (bool, bool) {
        match self {
            Self::Top | Self::Bottom => (false, true),
            Self::Left | Self::Right => (true, false),
            Self::Middle => (false, false),
            _ => (true, true),
        }
    }

    /// The rectangle after its handle was dragged to `to`, which may turn it inside out.
    pub fn resize(self, rect: &Rect, to: Point) -> Rect {
        let (mut a, mut b) = (
            Point::new(rect.x, rect.y),
            Point::new(rect.right(), rect.bottom()),
        );
        if matches!(
            self,
            Self::TopLeft | Self::Left | Self::BottomLeft | Self::From
        ) {
            a.x = to.x;
        }
        if matches!(
            self,
            Self::TopLeft | Self::Top | Self::TopRight | Self::From
        ) {
            a.y = to.y;
        }
        if matches!(
            self,
            Self::TopRight | Self::Right | Self::BottomRight | Self::To
        ) {
            b.x = to.x;
        }
        if matches!(
            self,
            Self::BottomLeft | Self::Bottom | Self::BottomRight | Self::To
        ) {
            b.y = to.y;
        }
        Rect::from_corners(a, b)
    }

    /// Like [`Self::resize`], with the width of the rectangle being `ratio` times its height and
    /// nothing of it outside of `limit`.
    pub fn resize_in_ratio(self, rect: &Rect, to: Point, ratio: f32, limit: &Rect) -> Rect {
        let free = self.resize(rect, to);
        let (across, down) = self.moves();
        let width = match (across, down) {
            (true, false) => free.width,
            (false, true) => free.height * ratio,
            _ => free.width.max(free.height * ratio),
        };
        // What stays where it is: the opposite corner, or the middle of the opposite side.
        let (left, top) = (
            matches!(self, Self::TopLeft | Self::Left | Self::BottomLeft),
            matches!(self, Self::TopLeft | Self::Top | Self::TopRight),
        );
        let hold = Point::new(
            match across {
                true if left => rect.right(),
                true => rect.x,
                false => rect.x + rect.width / 2.,
            },
            match down {
                true if top => rect.bottom(),
                true => rect.y,
                false => rect.y + rect.height / 2.,
            },
        );
        // Where the rectangle starts from there on each axis, as a part of its size.
        let start = |moves: bool, hold: f32, to: f32, before: bool| match moves {
            false => -0.5,
            true if to < hold || (to == hold && before) => -1.,
            true => 0.,
        };
        let x = start(across, hold.x, to.x, left);
        let y = start(down, hold.y, to.y, top);
        let room = |start: f32, before: f32, after: f32| match start {
            -1. => before,
            0. => after,
            _ => before.min(after) * 2.,
        };
        let widest = room(x, hold.x - limit.x, limit.right() - hold.x);
        let highest = room(y, hold.y - limit.y, limit.bottom() - hold.y);
        let width = width.min(widest).min(highest * ratio).max(0.);
        let height = width / ratio;
        Rect::new(hold.x + x * width, hold.y + y * height, width, height)
    }
}

impl Shape {
    /// Whether the mark changes the picture itself, and so lies under all others.
    pub fn covers(&self) -> bool {
        matches!(self, Self::Mosaic { .. } | Self::Blur { .. })
    }
}

impl Annotation {
    /// Where the mark is, without the thickness of its lines. Marks line up by this.
    pub fn frame(&self) -> Rect {
        match &self.shape {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. } => *rect,
            Shape::Line { from, to, bend } | Shape::Arrow { from, to, bend } => {
                around(&curve(*from, *to, *bend))
            }
            Shape::Pen { points } | Shape::Highlighter { points } => around(points),
            Shape::Text {
                at,
                text,
                size,
                font,
                ..
            } => {
                let (width, height) = text::measure(text, *size, *font);
                Rect::new(at.x, at.y, width, height)
            }
            Shape::Step { at, size, .. } => grow(&Rect::new(at.x, at.y, 0., 0.), size / 2.),
            Shape::Magnifier { lens, radius, .. } => {
                grow(&Rect::new(lens.x, lens.y, 0., 0.), *radius)
            }
        }
    }

    /// The area the mark covers, thickness included.
    pub fn bounds(&self) -> Rect {
        let half = self.style.width / 2. + 1.;
        match &self.shape {
            Shape::Rectangle { rect, .. } | Shape::Ellipse { rect } => grow(rect, half),
            Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. } => *rect,
            Shape::Line { .. } => grow(&self.frame(), half),
            Shape::Arrow { .. } => grow(&self.frame(), self.style.width * 2.5 + 2.),
            Shape::Pen { points } => grow(&around(points), half),
            Shape::Highlighter { points } => grow(&around(points), self.style.width * 2.5 + 1.),
            Shape::Text {
                at,
                text,
                size,
                background,
                font,
            } => {
                let lines = grow(&self.frame(), if *background { size * 0.35 } else { 2. });
                let ink = text::ink(text, *size, *font);
                ink.map_or(lines, |ink| {
                    let ink = Rect::new(at.x + ink.x, at.y + ink.y, ink.width, ink.height);
                    union(&lines, &grow(&ink, 1.))
                })
            }
            Shape::Step { .. } => grow(&self.frame(), 1.),
            Shape::Magnifier {
                source,
                lens,
                radius,
                zoom,
            } => {
                let ring = grow(&Rect::new(lens.x, lens.y, 0., 0.), radius + half);
                let spot = grow(&Rect::new(source.x, source.y, 0., 0.), radius / zoom + half);
                union(&ring, &spot)
            }
        }
    }

    /// Whether a click at `point` picks the mark. Outlines are picked by their line, not by the
    /// empty space inside, so marks behind them stay within reach.
    pub fn hit(&self, point: Point, tolerance: f32) -> bool {
        let reach = self.style.width / 2. + tolerance;
        match &self.shape {
            Shape::Rectangle { rect, .. } => {
                grow(rect, reach).contains(point)
                    && (self.style.filled || !shrink(rect, reach).contains(point))
            }
            Shape::Ellipse { rect } => {
                in_ellipse(&grow(rect, reach), point)
                    && (self.style.filled || !in_ellipse(&shrink(rect, reach), point))
            }
            Shape::Line { from, to, bend } | Shape::Arrow { from, to, bend } => {
                near_path(&curve(*from, *to, *bend), point, reach)
            }
            Shape::Pen { points } => near_path(points, point, reach),
            Shape::Highlighter { points } => {
                near_path(points, point, self.style.width * 2.5 + tolerance)
            }
            Shape::Magnifier {
                source,
                lens,
                radius,
                zoom,
            } => {
                point.distance(*lens) <= radius + reach
                    || point.distance(*source) <= radius / zoom + reach
            }
            Shape::Spotlight {
                rect,
                form: Form::Ellipse,
                ..
            } => {
                in_ellipse(&grow(rect, tolerance), point)
                    && !in_ellipse(&shrink(rect, tolerance), point)
            }
            Shape::Spotlight { rect, .. } => {
                grow(rect, tolerance).contains(point) && !shrink(rect, tolerance).contains(point)
            }
            _ => grow(&self.bounds(), tolerance).contains(point),
        }
    }

    /// Whether a frame drawn around `area` picks the mark. An outline that lies around all of the
    /// area is not meant.
    pub fn is_in(&self, area: &Rect) -> bool {
        let bounds = self.bounds();
        let is_outline = match self.shape {
            Shape::Rectangle { .. } | Shape::Ellipse { .. } => !self.style.filled,
            Shape::Spotlight { .. } => true,
            _ => false,
        };
        let inner = shrink(&bounds, self.style.width + 2.);
        let is_around = is_outline && inner.intersect(area) == *area;
        !bounds.intersect(area).is_empty() && !is_around
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        let shift = |point: &mut Point| {
            point.x += dx;
            point.y += dy;
        };
        match &mut self.shape {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. } => *rect = rect.translate(dx, dy),
            Shape::Line { from, to, .. } | Shape::Arrow { from, to, .. } => {
                shift(from);
                shift(to);
            }
            Shape::Pen { points } | Shape::Highlighter { points } => {
                points.iter_mut().for_each(shift)
            }
            Shape::Text { at, .. } | Shape::Step { at, .. } => shift(at),
            // The lens moves; what it looks at stays.
            Shape::Magnifier { lens, .. } => shift(lens),
        }
    }

    /// Puts the mark where it belongs in a picture that begins somewhere else. Unlike a mark that
    /// is moved, a lens keeps looking at the same thing.
    pub fn rebase(&mut self, dx: f32, dy: f32) {
        self.translate(dx, dy);
        if let Shape::Magnifier { source, .. } = &mut self.shape {
            source.x += dx;
            source.y += dy;
        }
    }

    pub fn handles(&self) -> Vec<(Handle, Point)> {
        match &self.shape {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. } => Handle::CORNERS_AND_SIDES
                .map(|handle| (handle, handle.position(rect)))
                .to_vec(),
            Shape::Line { from, to, bend } | Shape::Arrow { from, to, bend } => vec![
                (Handle::From, *from),
                (Handle::To, *to),
                (Handle::Middle, middle(*from, *to, *bend)),
            ],
            Shape::Magnifier { source, .. } => vec![(Handle::From, *source)],
            _ => Vec::new(),
        }
    }

    pub fn drag_handle(&mut self, handle: Handle, to: Point) {
        match &mut self.shape {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Mosaic { rect, .. }
            | Shape::Blur { rect, .. }
            | Shape::Spotlight { rect, .. } => *rect = handle.resize(rect, to),
            Shape::Line {
                from,
                to: end,
                bend,
            }
            | Shape::Arrow {
                from,
                to: end,
                bend,
            } => match handle {
                Handle::From => *from = to,
                Handle::Middle => *bend = bend_through(*from, *end, to),
                _ => *end = to,
            },
            Shape::Magnifier { source, .. } => *source = to,
            _ => {}
        }
    }
}

/// Where marks go among each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Front,
    Forward,
    Backward,
    Back,
}

/// The marks on one image, with every step back.
#[derive(Clone, Debug, Default)]
pub struct Document {
    items: Vec<Annotation>,
    undo: Vec<Vec<Annotation>>,
    redo: Vec<Vec<Annotation>>,
    next_id: u64,
}

impl Document {
    pub fn from_items(items: Vec<Annotation>) -> Self {
        let next_id = items.iter().map(|item| item.id + 1).max().unwrap_or(0);
        Self {
            items,
            next_id,
            ..Self::default()
        }
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.items.iter().find(|item| item.id == id)
    }

    pub fn add(&mut self, shape: Shape, style: Style) -> u64 {
        self.checkpoint();
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Annotation { id, shape, style });
        id
    }

    /// Remembers the marks as they are. Call before a drag, then change them with [`Self::edit`].
    pub fn checkpoint(&mut self) {
        self.undo.push(self.items.clone());
        self.redo.clear();
    }

    /// Drops the last checkpoint when nothing has changed since, so undo never does nothing.
    pub fn forget_unchanged(&mut self) {
        if self.undo.last() == Some(&self.items) {
            self.undo.pop();
        }
    }

    /// Goes back to the last checkpoint as if nothing had happened since.
    pub fn discard(&mut self) {
        if let Some(items) = self.undo.pop() {
            self.items = items;
        }
    }

    pub fn edit(&mut self, id: u64, change: impl FnOnce(&mut Annotation)) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            change(item);
        }
    }

    /// Gives all spotlights the same shade, as a picture has only one.
    pub fn shade(&mut self, new: u8) {
        for item in &mut self.items {
            if let Shape::Spotlight { shade, .. } = &mut item.shape {
                *shade = new;
            }
        }
    }

    pub fn remove(&mut self, ids: &[u64]) {
        self.checkpoint();
        self.items.retain(|item| !ids.contains(&item.id));
        self.forget_unchanged();
    }

    /// Adds copies of marks over all others, moved by a distance. Copied numbers count on.
    pub fn duplicate(&mut self, ids: &[u64], dx: f32, dy: f32) -> Vec<u64> {
        let chosen = self.items.iter().filter(|item| ids.contains(&item.id));
        let copies: Vec<Annotation> = chosen.cloned().collect();
        if copies.is_empty() {
            return Vec::new();
        }
        self.checkpoint();
        let mut added = Vec::new();
        for mut copy in copies {
            copy.id = self.next_id;
            self.next_id += 1;
            copy.translate(dx, dy);
            let next = self.next_step();
            if let Shape::Step { number, .. } = &mut copy.shape {
                *number = next;
            }
            added.push(copy.id);
            self.items.push(copy);
        }
        added
    }

    /// Puts marks over or under others. Among each other they stay as they are.
    pub fn reorder(&mut self, ids: &[u64], order: Order) {
        self.checkpoint();
        let is_chosen = |item: &Annotation| ids.contains(&item.id);
        match order {
            // The sort is stable, so everything else keeps its place.
            Order::Front => self.items.sort_by_key(is_chosen),
            Order::Back => self.items.sort_by_key(|item| !is_chosen(item)),
            Order::Forward => {
                for index in (1..self.items.len()).rev() {
                    if is_chosen(&self.items[index - 1]) && !is_chosen(&self.items[index]) {
                        self.items.swap(index - 1, index);
                    }
                }
            }
            Order::Backward => {
                for index in 1..self.items.len() {
                    if is_chosen(&self.items[index]) && !is_chosen(&self.items[index - 1]) {
                        self.items.swap(index - 1, index);
                    }
                }
            }
        }
        self.forget_unchanged();
    }

    /// The marks picked by a frame that is drawn around them.
    pub fn pick(&self, area: &Rect) -> Vec<u64> {
        let picked = self.items.iter().filter(|item| item.is_in(area));
        picked.map(|item| item.id).collect()
    }

    pub fn undo(&mut self) -> bool {
        let Some(items) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.items, items));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(items) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.items, items));
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The topmost mark at a point.
    pub fn hit(&self, point: Point, tolerance: f32) -> Option<u64> {
        self.items
            .iter()
            .rev()
            .find(|item| item.hit(point, tolerance))
            .map(|item| item.id)
    }

    pub fn next_step(&self) -> u32 {
        let numbers = self.items.iter().filter_map(|item| match item.shape {
            Shape::Step { number, .. } => Some(number),
            _ => None,
        });
        numbers.max().unwrap_or(0) + 1
    }
}

/// The middle of a line that is bent to the side.
fn middle(from: Point, to: Point, bend: f32) -> Point {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    Point::new(
        (from.x + to.x) / 2. - dy * bend,
        (from.y + to.y) / 2. + dx * bend,
    )
}

/// How far a line has to bend to run past `through`. Nearly straight counts as straight.
fn bend_through(from: Point, to: Point, through: Point) -> f32 {
    const LEAST: f32 = 0.03;
    const MOST: f32 = 1.;
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let straight = middle(from, to, 0.);
    let (x, y) = (through.x - straight.x, through.y - straight.y);
    let length = dx * dx + dy * dy;
    if length == 0. {
        return 0.;
    }
    let bend = ((y * dx - x * dy) / length).clamp(-MOST, MOST);
    if bend.abs() < LEAST { 0. } else { bend }
}

/// The points along a line, just its ends when it is straight.
pub(crate) fn curve(from: Point, to: Point, bend: f32) -> Vec<Point> {
    const PIECES: u32 = 40;
    if bend == 0. {
        return vec![from, to];
    }
    // The curve runs through the middle, so what pulls it there lies twice as far out.
    let pull = middle(from, to, bend * 2.);
    let mix = |a: f32, b: f32, c: f32, part: f32| {
        let rest = 1. - part;
        a * rest * rest + b * 2. * rest * part + c * part * part
    };
    (0..=PIECES)
        .map(|piece| piece as f32 / PIECES as f32)
        .map(|part| {
            Point::new(
                mix(from.x, pull.x, to.x, part),
                mix(from.y, pull.y, to.y, part),
            )
        })
        .collect()
}

pub(crate) fn grow(rect: &Rect, by: f32) -> Rect {
    Rect::new(
        rect.x - by,
        rect.y - by,
        rect.width + by * 2.,
        rect.height + by * 2.,
    )
}

fn shrink(rect: &Rect, by: f32) -> Rect {
    let (dx, dy) = (by.min(rect.width / 2.), by.min(rect.height / 2.));
    Rect::new(
        rect.x + dx,
        rect.y + dy,
        rect.width - dx * 2.,
        rect.height - dy * 2.,
    )
}

pub fn union(a: &Rect, b: &Rect) -> Rect {
    Rect::from_corners(
        Point::new(a.x.min(b.x), a.y.min(b.y)),
        Point::new(a.right().max(b.right()), a.bottom().max(b.bottom())),
    )
}

fn around(points: &[Point]) -> Rect {
    let mut points = points.iter();
    let Some(first) = points.next() else {
        return Rect::default();
    };
    points.fold(Rect::new(first.x, first.y, 0., 0.), |rect, point| {
        union(&rect, &Rect::new(point.x, point.y, 0., 0.))
    })
}

fn in_ellipse(rect: &Rect, point: Point) -> bool {
    if rect.is_empty() {
        return false;
    }
    let x = (point.x - rect.x - rect.width / 2.) / (rect.width / 2.);
    let y = (point.y - rect.y - rect.height / 2.) / (rect.height / 2.);
    x * x + y * y <= 1.
}

fn segment_distance(point: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx * dx + dy * dy;
    let along = if length == 0. {
        0.
    } else {
        (((point.x - a.x) * dx + (point.y - a.y) * dy) / length).clamp(0., 1.)
    };
    point.distance(Point::new(a.x + dx * along, a.y + dy * along))
}

fn near_path(points: &[Point], point: Point, reach: f32) -> bool {
    match points {
        [only] => point.distance(*only) <= reach,
        _ => points
            .windows(2)
            .any(|pair| segment_distance(point, pair[0], pair[1]) <= reach),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: Style = Style {
        color: [255, 0, 0, 255],
        width: 4.,
        filled: false,
        dash: Dash::Solid,
        double: false,
    };

    fn rectangle(x: f32) -> Shape {
        Shape::Rectangle {
            rect: Rect::new(x, 0., 100., 100.),
            radius: 0.,
        }
    }

    #[test]
    fn an_outline_is_picked_by_its_line_only() {
        let mut document = Document::default();
        let id = document.add(rectangle(0.), STYLE);
        assert_eq!(document.hit(Point::new(1., 50.), 3.), Some(id));
        assert_eq!(document.hit(Point::new(50., 50.), 3.), None);
        document.edit(id, |item| item.style.filled = true);
        assert_eq!(document.hit(Point::new(50., 50.), 3.), Some(id));
    }

    #[test]
    fn undo_and_redo_walk_the_same_steps() {
        let mut document = Document::default();
        let first = document.add(rectangle(0.), STYLE);
        document.checkpoint();
        document.edit(first, |item| item.translate(10., 0.));
        document.remove(&[first]);
        assert!(document.items().is_empty());
        assert!(document.undo());
        assert_eq!(document.items()[0].shape, rectangle(10.));
        assert!(document.undo());
        assert_eq!(document.items()[0].shape, rectangle(0.));
        assert!(document.redo() && document.redo() && !document.redo());
        assert!(document.items().is_empty());
    }

    #[test]
    fn a_drag_that_changes_nothing_leaves_no_step() {
        let mut document = Document::default();
        document.add(rectangle(0.), STYLE);
        document.checkpoint();
        document.forget_unchanged();
        assert!(document.undo());
        assert!(!document.can_undo());
    }

    #[test]
    fn a_discarded_mark_leaves_nothing_to_undo_or_redo() {
        let mut document = Document::default();
        document.add(rectangle(0.), STYLE);
        document.discard();
        assert!(document.items().is_empty() && !document.can_undo() && !document.can_redo());
    }

    #[test]
    fn dragging_a_corner_past_the_other_turns_the_rectangle_over() {
        let rect = Handle::TopLeft.resize(&Rect::new(10., 10., 20., 20.), Point::new(50., 0.));
        assert_eq!(rect, Rect::new(30., 0., 20., 30.));
    }

    #[test]
    fn a_ratio_holds_whichever_handle_is_dragged() {
        let (rect, limit) = (
            Rect::new(100., 100., 40., 20.),
            Rect::new(0., 0., 400., 300.),
        );
        let resize = |handle: Handle, x: f32, y: f32| {
            handle.resize_in_ratio(&rect, Point::new(x, y), 2., &limit)
        };
        let corner = resize(Handle::BottomRight, 180., 110.);
        assert_eq!(corner, Rect::new(100., 100., 80., 40.));
        let other = resize(Handle::TopLeft, 80., 110.);
        assert_eq!(other, Rect::new(80., 90., 60., 30.));
        // A side takes the others along evenly.
        assert_eq!(
            resize(Handle::Right, 180., 0.),
            Rect::new(100., 90., 80., 40.)
        );
        assert_eq!(resize(Handle::Top, 0., 80.), Rect::new(80., 80., 80., 40.));
        // Past the corner that stays, and past the edge.
        let over = resize(Handle::TopLeft, 160., 130.);
        assert_eq!(over, Rect::new(140., 120., 20., 10.));
        let far = resize(Handle::BottomRight, 9000., 9000.);
        assert_eq!(far, Rect::new(100., 100., 300., 150.));
    }

    #[test]
    fn a_lens_looks_at_the_same_thing_in_a_part_of_the_picture_and_back() {
        let lens = Shape::Magnifier {
            source: Point::new(130., 90.),
            lens: Point::new(200., 160.),
            radius: 40.,
            zoom: 2.,
        };
        let whole = Annotation {
            id: 0,
            shape: lens,
            style: STYLE,
        };
        let mut part = whole.clone();
        part.rebase(-100., -50.);
        let Shape::Magnifier { source, lens, .. } = part.shape else {
            unreachable!()
        };
        assert_eq!(source, Point::new(30., 40.));
        assert_eq!(lens, Point::new(100., 110.));
        part.rebase(100., 50.);
        assert_eq!(part, whole);
        // Moving it by hand changes only where it is.
        part.translate(5., 5.);
        assert!(matches!(part.shape, Shape::Magnifier { source, .. } if source.x == 130.));
    }

    #[test]
    fn steps_count_on_from_the_highest_number() {
        let mut document = Document::default();
        for number in [1, 2, 7] {
            document.add(
                Shape::Step {
                    at: Point::default(),
                    number,
                    size: 40.,
                },
                STYLE,
            );
        }
        assert_eq!(document.next_step(), 8);
    }

    #[test]
    fn a_bent_line_is_picked_where_it_runs() {
        let mut line = Annotation {
            id: 0,
            shape: Shape::Line {
                from: Point::new(0., 0.),
                to: Point::new(100., 0.),
                bend: 0.,
            },
            style: STYLE,
        };
        assert!(line.hit(Point::new(50., 0.), 3.));
        line.drag_handle(Handle::Middle, Point::new(80., 30.));
        let middle = line.handles().into_iter().find(|h| h.0 == Handle::Middle);
        // The bow stays even: only how far it goes to the side counts.
        assert!(middle.unwrap().1.distance(Point::new(50., 30.)) < 0.01);
        assert!(line.hit(Point::new(50., 30.), 3.) && !line.hit(Point::new(50., 0.), 3.));
        assert!(line.bounds().contains(Point::new(50., 30.)));
        line.drag_handle(Handle::Middle, Point::new(50., 2.));
        assert!(matches!(line.shape, Shape::Line { bend: 0., .. }));
    }

    #[test]
    fn marks_go_over_and_under_each_other() {
        let mut document = Document::default();
        let ids: Vec<u64> = (0..4)
            .map(|index| document.add(rectangle(index as f32), STYLE))
            .collect();
        let order = |document: &Document| -> Vec<u64> {
            document.items().iter().map(|item| item.id).collect()
        };
        document.reorder(&[ids[0], ids[1]], Order::Forward);
        assert_eq!(order(&document), [2, 0, 1, 3]);
        document.reorder(&[ids[0]], Order::Front);
        assert_eq!(order(&document), [2, 1, 3, 0]);
        document.reorder(&[ids[3], ids[0]], Order::Backward);
        assert_eq!(order(&document), [2, 3, 0, 1]);
        document.reorder(&[ids[1]], Order::Back);
        assert_eq!(order(&document), [1, 2, 3, 0]);
        // Going further back than the back is not a step to undo.
        document.reorder(&[ids[1]], Order::Back);
        assert!(document.undo());
        assert_eq!(order(&document), [2, 3, 0, 1]);
    }

    #[test]
    fn copies_are_marks_of_their_own_and_numbers_count_on() {
        let mut document = Document::default();
        let first = document.add(rectangle(0.), STYLE);
        let step = Shape::Step {
            at: Point::default(),
            number: 1,
            size: 40.,
        };
        let second = document.add(step, STYLE);
        let copies = document.duplicate(&[first, second], 10., 5.);
        assert_eq!(copies.len(), 2);
        let copy = |index: usize| document.get(copies[index]).unwrap();
        assert_eq!(copy(0).frame(), Rect::new(10., 5., 100., 100.));
        assert!(matches!(copy(1).shape, Shape::Step { number: 2, at, .. } if at.x == 10.));
        assert!(document.undo());
        assert_eq!(document.items().len(), 2);
        assert!(document.duplicate(&[99], 1., 1.).is_empty() && document.can_redo());
    }

    #[test]
    fn a_frame_picks_what_it_touches_but_not_what_is_around_it() {
        let mut document = Document::default();
        let around = document.add(rectangle(0.), STYLE);
        let step = Shape::Step {
            at: Point::new(50., 50.),
            number: 1,
            size: 20.,
        };
        let inside = document.add(step, STYLE);
        assert_eq!(document.pick(&Rect::new(30., 30., 30., 30.)), [inside]);
        assert_eq!(document.pick(&Rect::new(90., 30., 30., 30.)), [around]);
        assert_eq!(document.pick(&Rect::new(-5., -5., 200., 200.)).len(), 2);
    }

    #[test]
    fn marks_from_before_there_were_dashes_and_bends_can_be_read() {
        let old = r#"{"id":3,"shape":{"kind":"arrow","from":{"x":1,"y":2},"to":{"x":3,"y":4}},
            "style":{"color":[1,2,3,255],"width":4.0,"filled":false}}"#;
        let mark: Annotation = serde_json::from_str(old).unwrap();
        assert_eq!((mark.style.dash, mark.style.double), (Dash::Solid, false));
        assert!(matches!(mark.shape, Shape::Arrow { bend: 0., .. }));
    }

    #[test]
    fn ids_stay_unique_after_loading() {
        let mut document = Document::default();
        document.add(rectangle(0.), STYLE);
        let json = serde_json::to_string(document.items()).unwrap();
        let mut loaded = Document::from_items(serde_json::from_str(&json).unwrap());
        assert_eq!(loaded.items(), document.items());
        assert_eq!(loaded.add(rectangle(5.), STYLE), 1);
    }
}

//! Draws marks. The screen shows the same pixels an exported file gets.

use anyhow::{Context, Result};
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pattern,
    Pixmap, PixmapPaint, PixmapRef, SpreadMode, Stroke, StrokeDash, Transform,
};

use crate::annotation::{Annotation, Color, Dash, Form, Shape, Style, curve, grow};
use crate::text::{self, Font};
use crate::{Bitmap, Point, Rect};

/// How round the corners of a rounded spotlight are, in points.
const SPOTLIGHT_RADIUS: f32 = 12.;
const HIGHLIGHTER_ALPHA: u8 = 96;

/// A mark drawn on its own, to lay over the image at `x`, `y`.
#[derive(Clone)]
pub struct Sprite {
    pub x: i32,
    pub y: i32,
    pub image: Bitmap,
}

/// Draws one mark. Blurs, mosaics and lenses read from `base`, never from other marks. Nothing
/// comes back for spotlights, which are drawn together, or for marks that lie
/// outside the image.
pub fn sprite(base: &Bitmap, item: &Annotation) -> Option<Sprite> {
    if matches!(item.shape, Shape::Spotlight { .. }) {
        return None;
    }
    let area = pixel_area(&item.bounds(), base)?;
    let mut target = Pixmap::new(area.width as u32, area.height as u32)?;
    let at = Transform::from_translate(-area.x, -area.y);
    // Marks are drawn solid and fade as a whole, so that what lies over itself does not show.
    let [red, green, blue, opacity] = item.style.color;
    let style = &Style {
        color: [red, green, blue, 255],
        ..item.style
    };
    match &item.shape {
        Shape::Rectangle { rect, radius } => {
            outline(&mut target, &rounded(rect, *radius)?, style, at)
        }
        Shape::Ellipse { rect } => {
            let path = PathBuilder::from_oval(skia(rect)?)?;
            outline(&mut target, &path, style, at);
        }
        Shape::Line { from, to, bend } => stroke(
            &mut target,
            &polyline(&curve(*from, *to, *bend))?,
            style,
            at,
        ),
        Shape::Arrow { from, to, bend } => {
            let (heads, line) = arrow(&curve(*from, *to, *bend), style)?;
            target.fill_path(&heads, &paint(style.color), FillRule::Winding, at, None);
            if let Some((line, width)) = line {
                stroke(&mut target, &line, &Style { width, ..*style }, at);
            }
        }
        Shape::Pen { points } => stroke(&mut target, &smooth(points)?, style, at),
        Shape::Highlighter { points } => {
            let style = Style {
                color: [red, green, blue, HIGHLIGHTER_ALPHA],
                width: style.width * 5.,
                dash: Dash::Solid,
                ..*style
            };
            stroke(&mut target, &smooth(points)?, &style, at);
        }
        Shape::Text {
            at: origin,
            text,
            size,
            background,
            font,
        } => {
            let ink = if *background {
                let (width, height) = text::measure(text, *size, *font);
                let plate = grow(&Rect::new(origin.x, origin.y, width, height), size * 0.3);
                let path = rounded(&plate, size * 0.25)?;
                target.fill_path(&path, &paint(style.color), FillRule::Winding, at, None);
                readable_on(style.color)
            } else {
                style.color
            };
            text::draw(
                &mut target,
                text,
                *size,
                *font,
                (origin.x - area.x, origin.y - area.y),
                ink,
            );
        }
        Shape::Step {
            at: center,
            number,
            size,
        } => {
            let circle = PathBuilder::from_circle(center.x, center.y, size / 2.)?;
            target.fill_path(&circle, &paint(style.color), FillRule::Winding, at, None);
            let label = number.to_string();
            let font = size * if label.len() > 2 { 0.42 } else { 0.56 };
            let (width, height) = text::measure(&label, font, Font::default());
            let (x, y) = (
                center.x - width / 2. - area.x,
                center.y - height / 2. - area.y,
            );
            let ink = readable_on(style.color);
            text::draw(&mut target, &label, font, Font::default(), (x, y), ink);
        }
        Shape::Mosaic { block, .. } => mosaic(&mut target, base, &area, *block),
        Shape::Blur { radius, .. } => blur(&mut target, base, &area, *radius),
        Shape::Magnifier {
            source,
            lens,
            radius,
            zoom,
        } => magnify(&mut target, base, *source, *lens, *radius, *zoom, style, at)?,
        Shape::Spotlight { .. } => return None,
    }
    let is_ink = !item.shape.covers() && !matches!(item.shape, Shape::Magnifier { .. });
    if is_ink && opacity < 255 {
        for part in target.data_mut() {
            *part = ((u16::from(*part) * u16::from(opacity) + 127) / 255) as u8;
        }
    }
    let image = Bitmap::new(target.width(), target.height(), base.scale, target.take()).ok()?;
    Some(Sprite {
        x: area.x as i32,
        y: area.y as i32,
        image,
    })
}

/// Rectangles that together cover `area` except for the lit parts, none over another.
pub fn shaded_parts(area: Rect, lit: &[Rect]) -> Vec<Rect> {
    let lit: Vec<Rect> = lit.iter().map(|rect| rect.intersect(&area)).collect();
    let edges = |from: f32, to: f32, inner: Vec<[f32; 2]>| {
        let mut edges: Vec<f32> = inner.into_iter().flatten().chain([from, to]).collect();
        edges.sort_by(f32::total_cmp);
        edges.dedup();
        edges
    };
    let rows = edges(
        area.y,
        area.bottom(),
        lit.iter().map(|r| [r.y, r.bottom()]).collect(),
    );
    let columns = edges(
        area.x,
        area.right(),
        lit.iter().map(|r| [r.x, r.right()]).collect(),
    );
    let mut parts: Vec<Rect> = Vec::new();
    for row in rows.windows(2) {
        let mut open: Option<Rect> = None;
        for column in columns.windows(2) {
            let cell = Rect::new(column[0], row[0], column[1] - column[0], row[1] - row[0]);
            let middle = Point::new(cell.x + cell.width / 2., cell.y + cell.height / 2.);
            if lit.iter().any(|rect| rect.contains(middle)) {
                parts.extend(open.take());
            } else {
                open = Some(open.map_or(cell, |open| {
                    Rect::new(open.x, open.y, open.width + cell.width, open.height)
                }));
            }
        }
        parts.extend(open);
    }
    parts
}

/// What darkens a picture around its spotlights.
pub struct Shade {
    /// How dark it gets, from 0 to 255.
    pub strength: u8,
    /// Where it is just dark, which is most of the picture.
    pub plain: Vec<Rect>,
    /// What lies along round edges.
    pub edges: Vec<Sprite>,
}

/// The spotlights among some marks.
pub fn spotlights(items: &[Annotation]) -> Vec<Shape> {
    let is_spotlight = |item: &&Annotation| matches!(item.shape, Shape::Spotlight { .. });
    let spotlights = items.iter().filter(is_spotlight);
    spotlights.map(|item| item.shape.clone()).collect()
}

/// The shade around all spotlights, or nothing when there are none. A picture that is shown in
/// another size gets all of it `in_one` piece if any of it is round, as pieces that are scaled do not
/// quite meet.
pub fn shade(base: &Bitmap, spotlights: &[Shape], in_one: bool) -> Option<Shade> {
    let spots: Vec<_> = spotlights
        .iter()
        .filter_map(|shape| match shape {
            Shape::Spotlight { rect, form, shade } => Some((whole(rect), *form, *shade)),
            _ => None,
        })
        .collect();
    let strength = spots.iter().map(|(_, _, shade)| *shade).max()?;
    let radius = SPOTLIGHT_RADIUS * base.scale;
    let (mut lit, mut round) = (Vec::new(), Vec::new());
    for (rect, form, _) in &spots {
        let (inner, edges) = round_edges(rect, *form, radius);
        lit.extend(inner);
        round.extend(edges.iter().filter_map(|edge| pixel_area(edge, base)));
    }
    let all = Rect::new(0., 0., base.width as f32, base.height as f32);
    if in_one && !round.is_empty() {
        round = vec![all];
    }
    lit.extend(&round);
    let outlines: Vec<Path> = spots
        .iter()
        .filter_map(|(rect, form, _)| match form {
            Form::Rectangle => Some(PathBuilder::from_rect(skia(rect)?)),
            Form::Rounded => rounded(rect, radius),
            Form::Ellipse => PathBuilder::from_oval(skia(rect)?),
        })
        .collect();
    let edge = |(index, area): (usize, &Rect)| {
        let mut target = Pixmap::new(area.width as u32, area.height as u32)?;
        target.fill(tiny_skia::Color::from_rgba8(0, 0, 0, strength));
        let at = Transform::from_translate(-area.x, -area.y);
        let light = Paint {
            blend_mode: BlendMode::DestinationOut,
            ..paint([0, 0, 0, 255])
        };
        for outline in &outlines {
            target.fill_path(outline, &light, FillRule::Winding, at, None);
        }
        // Where two of these meet, the first one is dark enough.
        for before in &round[..index] {
            let shared = before.intersect(area);
            if !shared.is_empty() {
                target.fill_rect(skia(&shared)?, &light, at, None);
            }
        }
        let image = Bitmap::new(target.width(), target.height(), base.scale, target.take()).ok()?;
        Some(Sprite {
            x: area.x as i32,
            y: area.y as i32,
            image,
        })
    };
    Some(Shade {
        strength,
        plain: shaded_parts(all, &lit),
        edges: round.iter().enumerate().filter_map(edge).collect(),
    })
}

/// The whole pixels nearest to a rectangle. Between parts that end inside of a pixel there would be
/// a lighter line.
fn whole(rect: &Rect) -> Rect {
    Rect::from_corners(
        Point::new(rect.x.round(), rect.y.round()),
        Point::new(rect.right().round(), rect.bottom().round()),
    )
}

/// Splits a spotlight into parts that are lit all over and strips of whole pixels along what is
/// round about it.
fn round_edges(rect: &Rect, form: Form, radius: f32) -> (Vec<Rect>, Vec<Rect>) {
    let (across, down) = match form {
        Form::Rectangle => return (vec![*rect], Vec::new()),
        Form::Rounded => (0., radius.min(rect.width / 2.).min(rect.height / 2.)),
        // The largest rectangle inside an ellipse leaves this much on each side.
        Form::Ellipse => (rect.width * 0.1465, rect.height * 0.1465),
    };
    let (top, bottom) = ((rect.y + down).ceil(), (rect.bottom() - down).floor());
    let (left, right) = match form {
        Form::Ellipse => ((rect.x + across).ceil(), (rect.right() - across).floor()),
        _ => (rect.x, rect.right()),
    };
    if bottom <= top || right <= left {
        return (Vec::new(), vec![*rect]);
    }
    let part = |x: f32, y: f32, right: f32, bottom: f32| Rect::new(x, y, right - x, bottom - y);
    let mut edges = vec![
        part(rect.x, rect.y, rect.right(), top),
        part(rect.x, bottom, rect.right(), rect.bottom()),
    ];
    if form == Form::Ellipse {
        edges.push(part(rect.x, top, left, bottom));
        edges.push(part(right, top, rect.right(), bottom));
    }
    (vec![part(left, top, right, bottom)], edges)
}

/// All of the shade around the spotlights in one picture.
fn shaded(base: &Bitmap, items: &[Annotation]) -> Option<Sprite> {
    let shade = shade(base, &spotlights(items), false)?;
    let mut target = Pixmap::new(base.width, base.height)?;
    for part in &shade.plain {
        let dark = paint([0, 0, 0, shade.strength]);
        target.fill_rect(skia(part)?, &dark, Transform::identity(), None);
    }
    for Sprite { x, y, image } in &shade.edges {
        let (image, paint) = (view(image)?, PixmapPaint::default());
        target.draw_pixmap(*x, *y, image, &paint, Transform::identity(), None);
    }
    let image = Bitmap::new(target.width(), target.height(), base.scale, target.take()).ok()?;
    Some(Sprite { x: 0, y: 0, image })
}

/// The image with all marks drawn into it.
pub fn flatten(base: &Bitmap, items: &[Annotation]) -> Result<Bitmap> {
    if items.is_empty() {
        return Ok(base.clone());
    }
    let size = tiny_skia::IntSize::from_wh(base.width, base.height).context("an empty image")?;
    let mut target = Pixmap::from_vec(base.pixels.to_vec(), size).context("an odd image size")?;
    let (under, over): (Vec<_>, Vec<_>) = items.iter().partition(|item| item.shape.covers());
    let under = under.into_iter().filter_map(|item| sprite(base, item));
    let over = over.into_iter().filter_map(|item| sprite(base, item));
    for sprite in under.chain(shaded(base, items)).chain(over) {
        let image = view(&sprite.image).context("an empty mark")?;
        let paint = PixmapPaint::default();
        target.draw_pixmap(
            sprite.x,
            sprite.y,
            image,
            &paint,
            Transform::identity(),
            None,
        );
    }
    let image = Bitmap {
        pixels: target.take().into(),
        ..base.clone()
    };
    Ok(image.lit_like(base, (0, 0), items))
}

/// Black or white, whichever stands out more on a color.
pub fn readable_on([red, green, blue, _]: Color) -> Color {
    let light = 0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue);
    if light > 160. {
        [24, 24, 27, 255]
    } else {
        [255, 255, 255, 255]
    }
}

pub(crate) fn view(image: &Bitmap) -> Option<PixmapRef<'_>> {
    PixmapRef::from_bytes(&image.pixels, image.width, image.height)
}

/// The whole pixels a mark touches, cut to the image.
fn pixel_area(bounds: &Rect, base: &Bitmap) -> Option<Rect> {
    let whole = Rect::from_corners(
        Point::new(bounds.x.floor(), bounds.y.floor()),
        Point::new(bounds.right().ceil(), bounds.bottom().ceil()),
    );
    let area = whole.intersect(&Rect::new(0., 0., base.width as f32, base.height as f32));
    (!area.is_empty()).then_some(area)
}

fn skia(rect: &Rect) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_xywh(rect.x, rect.y, rect.width.max(0.1), rect.height.max(0.1))
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
    paint
}

fn stroke(target: &mut Pixmap, path: &Path, style: &Style, at: Transform) {
    let width = style.width;
    // The round ends of the dashes reach into the gaps between them.
    let dash = match style.dash {
        Dash::Solid => None,
        Dash::Dashed => StrokeDash::new(vec![width * 2.2, width * 2.6], 0.),
        Dash::Dotted => StrokeDash::new(vec![width * 0.01, width * 2.], 0.),
    };
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash,
        ..Stroke::default()
    };
    target.stroke_path(path, &paint(style.color), &stroke, at, None);
}

fn outline(target: &mut Pixmap, path: &Path, style: &Style, at: Transform) {
    if style.filled {
        target.fill_path(path, &paint(style.color), FillRule::Winding, at, None);
    }
    stroke(target, path, style, at);
}

pub(crate) fn rounded(rect: &Rect, radius: f32) -> Option<Path> {
    let radius = radius.min(rect.width / 2.).min(rect.height / 2.);
    if radius < 0.5 {
        return Some(PathBuilder::from_rect(skia(rect)?));
    }
    // How far the control points of a quarter circle lie from its corner.
    let pull = radius * 0.4477;
    let (left, top, right, bottom) = (rect.x, rect.y, rect.right(), rect.bottom());
    let mut path = PathBuilder::new();
    path.move_to(left + radius, top);
    path.line_to(right - radius, top);
    path.cubic_to(right - pull, top, right, top + pull, right, top + radius);
    path.line_to(right, bottom - radius);
    path.cubic_to(
        right,
        bottom - pull,
        right - pull,
        bottom,
        right - radius,
        bottom,
    );
    path.line_to(left + radius, bottom);
    path.cubic_to(
        left + pull,
        bottom,
        left,
        bottom - pull,
        left,
        bottom - radius,
    );
    path.line_to(left, top + radius);
    path.cubic_to(left, top + pull, left + pull, top, left + radius, top);
    path.close();
    path.finish()
}

fn polyline(points: &[Point]) -> Option<Path> {
    let (first, rest) = points.split_first()?;
    let mut path = PathBuilder::new();
    path.move_to(first.x, first.y);
    if rest.iter().all(|point| point == first) {
        // A path without length draws nothing; this one draws a dot.
        path.line_to(first.x + 0.01, first.y);
    }
    rest.iter().for_each(|point| path.line_to(point.x, point.y));
    path.finish()
}

/// A curve through the middles of the drawn points, which evens out a shaky hand.
fn smooth(points: &[Point]) -> Option<Path> {
    let [first, .., last] = points else {
        return polyline(points);
    };
    if points.len() == 2 {
        return polyline(points);
    }
    let mut path = PathBuilder::new();
    path.move_to(first.x, first.y);
    for pair in points[1..].windows(2) {
        let middle = Point::new((pair[0].x + pair[1].x) / 2., (pair[0].y + pair[1].y) / 2.);
        path.quad_to(pair[0].x, pair[0].y, middle.x, middle.y);
    }
    path.line_to(last.x, last.y);
    path.finish()
}

/// An arrow along a line, as what is to be filled and, when the line is broken, the line with its
/// thickness. With one head, it widens from its tail to that.
fn arrow(line: &[Point], style: &Style) -> Option<(Path, Option<(Path, f32)>)> {
    let way = Way::along(line);
    let length = way.length();
    if length < 1. {
        return None;
    }
    let width = style.width;
    let head = (width * 4.5).min(length * if style.double { 0.4 } else { 0.7 });
    let neck = width * 0.55 * (head / (width * 4.5));
    // The head is notched, so that the line runs into it.
    let notch = head * 0.82;
    let mut path = PathBuilder::new();
    let tip = |from: f32, to: f32, neck_at: f32| {
        // Corners of a head whose tip is at `to`.
        let ((base, _), (point, _)) = (way.at(from), way.at(to));
        let reach = base.distance(point).max(0.01);
        let (ux, uy) = ((point.x - base.x) / reach, (point.y - base.y) / reach);
        let barb = |side: f32| {
            Point::new(
                base.x - uy * head * 0.5 * side,
                base.y + ux * head * 0.5 * side,
            )
        };
        let (root, _) = way.at(neck_at);
        [barb(1.), point, barb(-1.), root]
    };
    let front = tip(length - head, length, length - notch);
    let back = style.double.then(|| tip(head, 0., notch));
    if style.dash != Dash::Solid {
        for corners in back.into_iter().chain([front]) {
            polygon(&mut path, &corners);
        }
        let start = if style.double { notch } else { 0. };
        let middle = way.between(start, length - head);
        return Some((path.finish()?, Some((polyline(&middle)?, neck * 2.))));
    }
    // Down one side of the line and up the other.
    let (start, end) = (if style.double { notch } else { 0. }, length - notch);
    let half = |along: f32| match style.double {
        true => neck,
        false => {
            let tail = width * 0.18;
            tail + (neck - tail) * (along / end.max(0.01)).clamp(0., 1.)
        }
    };
    let side = |side: f32| -> Vec<Point> {
        way.stops(start, end)
            .into_iter()
            .map(|along| {
                let (at, (ux, uy)) = way.at(along);
                let aside = half(along) * side;
                Point::new(at.x - uy * aside, at.y + ux * aside)
            })
            .collect()
    };
    let mut corners = side(1.);
    corners.extend(&front[..3]);
    corners.extend(side(-1.).into_iter().rev());
    if let Some([left, point, right, _]) = back {
        // Seen from the front, the other head has its sides swapped.
        corners.extend([left, point, right]);
    }
    polygon(&mut path, &corners);
    Some((path.finish()?, None))
}

fn polygon(path: &mut PathBuilder, corners: &[Point]) {
    for (index, corner) in corners.iter().enumerate() {
        if index == 0 {
            path.move_to(corner.x, corner.y)
        } else {
            path.line_to(corner.x, corner.y)
        }
    }
    path.close();
}

/// A line measured by how far along it one is.
struct Way<'a> {
    points: &'a [Point],
    /// How far each of the points is from the start.
    marks: Vec<f32>,
}

impl<'a> Way<'a> {
    fn along(points: &'a [Point]) -> Self {
        let mut far = 0.;
        let mut marks = vec![0.];
        for pair in points.windows(2) {
            far += pair[0].distance(pair[1]);
            marks.push(far);
        }
        Self { points, marks }
    }

    fn length(&self) -> f32 {
        self.marks.last().copied().unwrap_or(0.)
    }

    /// Where one is after going `along`, and in which direction.
    fn at(&self, along: f32) -> (Point, (f32, f32)) {
        let last = self.marks.len().saturating_sub(2);
        let index = self.marks[1..]
            .iter()
            .position(|mark| *mark >= along)
            .unwrap_or(last)
            .min(last);
        let (from, to) = (self.points[index], self.points[index + 1]);
        let length = from.distance(to).max(f32::EPSILON);
        let (ux, uy) = ((to.x - from.x) / length, (to.y - from.y) / length);
        let rest = along - self.marks[index];
        (Point::new(from.x + ux * rest, from.y + uy * rest), (ux, uy))
    }

    /// The two ends of a stretch and what lies between them.
    fn stops(&self, from: f32, to: f32) -> Vec<f32> {
        let inner = self.marks.iter().copied();
        let inner = inner.filter(|mark| *mark > from && *mark < to);
        [from].into_iter().chain(inner).chain([to]).collect()
    }

    fn between(&self, from: f32, to: f32) -> Vec<Point> {
        let stops = self.stops(from, to.max(from));
        stops.into_iter().map(|along| self.at(along).0).collect()
    }
}

/// Fills each block of a grid with its average color. The grid is fixed to the image, so moving
/// a mosaic over a text does not reveal it bit by bit.
fn mosaic(target: &mut Pixmap, base: &Bitmap, area: &Rect, block: f32) {
    let block = (block.round() as usize).max(2);
    let (left, top) = (area.x as usize, area.y as usize);
    let (width, height) = (target.width() as usize, target.height() as usize);
    let (stride, limit) = (base.width as usize, base.height as usize);
    let out = target.data_mut();
    for row in top / block..=(top + height - 1) / block {
        for column in left / block..=(left + width - 1) / block {
            let (x0, x1) = (column * block, ((column + 1) * block).min(stride));
            let (y0, y1) = (row * block, ((row + 1) * block).min(limit));
            let mut sum = [0u64; 4];
            for y in y0..y1 {
                let line = &base.pixels[(y * stride + x0) * 4..(y * stride + x1) * 4];
                for pixel in line.as_chunks::<4>().0 {
                    for (total, channel) in sum.iter_mut().zip(pixel) {
                        *total += u64::from(*channel);
                    }
                }
            }
            let count = ((x1 - x0) * (y1 - y0)) as u64;
            let average = sum.map(|total| (total / count.max(1)) as u8);
            for y in y0.max(top)..y1.min(top + height) {
                for x in x0.max(left)..x1.min(left + width) {
                    let start = ((y - top) * width + x - left) * 4;
                    out[start..start + 4].copy_from_slice(&average);
                }
            }
        }
    }
}

/// Three box blurs, which come close to a Gaussian one at a cost that does not grow with the
/// radius.
fn blur(target: &mut Pixmap, base: &Bitmap, area: &Rect, radius: f32) {
    let reach = (radius.round() as usize).max(1);
    let wide = grow(area, (reach * 3) as f32);
    let Ok(source) = base.crop(wide) else { return };
    let (width, height) = (source.width as usize, source.height as usize);
    let mut pixels = source.pixels.to_vec();
    let mut other = vec![0; pixels.len()];
    for _ in 0..3 {
        // Each pass blurs the rows and turns the image, so two passes restore it.
        blur_rows(&pixels, &mut other, width, height, reach);
        blur_rows(&other, &mut pixels, height, width, reach);
    }
    let (dx, dy) = (
        (area.x - wide.x.max(0.)) as usize,
        (area.y - wide.y.max(0.)) as usize,
    );
    let columns = target.width() as usize * 4;
    for (row, line) in target.data_mut().chunks_exact_mut(columns).enumerate() {
        let start = ((row + dy) * width + dx) * 4;
        line.copy_from_slice(&pixels[start..start + columns]);
    }
}

fn blur_rows(source: &[u8], turned: &mut [u8], width: usize, height: usize, reach: usize) {
    let span = (reach * 2 + 1) as u32;
    for y in 0..height {
        let row = source[y * width * 4..(y + 1) * width * 4]
            .as_chunks::<4>()
            .0;
        let at = |x: isize| row[x.clamp(0, width as isize - 1) as usize];
        let mut sum = [0u32; 4];
        for x in -(reach as isize)..=reach as isize {
            for (total, channel) in sum.iter_mut().zip(at(x)) {
                *total += u32::from(channel);
            }
        }
        for x in 0..width {
            let start = (x * height + y) * 4;
            for (out, total) in turned[start..start + 4].iter_mut().zip(sum) {
                *out = ((total + span / 2) / span) as u8;
            }
            let (enter, leave) = (
                at((x + reach + 1) as isize),
                at(x as isize - reach as isize),
            );
            for channel in 0..4 {
                sum[channel] += u32::from(enter[channel]);
                sum[channel] -= u32::from(leave[channel]);
            }
        }
    }
}

fn magnify(
    target: &mut Pixmap,
    base: &Bitmap,
    source: Point,
    lens: Point,
    radius: f32,
    zoom: f32,
    style: &Style,
    at: Transform,
) -> Option<()> {
    let spot = PathBuilder::from_circle(source.x, source.y, radius / zoom)?;
    let thin = Style {
        width: (style.width / 2.).max(1.),
        ..*style
    };
    stroke(target, &spot, &thin, at);
    // The lens keeps the point of the source under its middle.
    let enlarge = Transform::from_translate(-source.x, -source.y)
        .post_scale(zoom, zoom)
        .post_translate(lens.x, lens.y);
    let pattern = Pattern::new(
        view(base)?,
        SpreadMode::Pad,
        FilterQuality::Bicubic,
        1.,
        enlarge,
    );
    let circle = PathBuilder::from_circle(lens.x, lens.y, radius)?;
    let glass = Paint {
        shader: pattern,
        anti_alias: true,
        ..Paint::default()
    };
    target.fill_path(&circle, &glass, FillRule::Winding, at, None);
    stroke(target, &circle, style, at);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::USUAL_SHADE;

    const RED: Style = Style {
        color: [255, 0, 0, 255],
        width: 4.,
        filled: false,
        dash: Dash::Solid,
        double: false,
    };

    fn white(width: u32, height: u32) -> Bitmap {
        Bitmap::new(width, height, 2., vec![255; (width * height * 4) as usize]).unwrap()
    }

    fn item(shape: Shape, style: Style) -> Annotation {
        Annotation {
            id: 0,
            shape,
            style,
        }
    }

    /// Black and white columns, a pixel each.
    fn stripes(size: u32) -> Bitmap {
        let pixels = (0..size * size)
            .flat_map(|i| {
                if (i % size).is_multiple_of(2) {
                    [0, 0, 0, 255]
                } else {
                    [255; 4]
                }
            })
            .collect();
        Bitmap::new(size, size, 1., pixels).unwrap()
    }

    #[test]
    fn a_spotlight_dims_what_is_hidden_as_well() {
        let base = Bitmap::new(40, 40, 1., vec![255; 40 * 40 * 4]).unwrap();
        let style = Style {
            color: [0, 0, 0, 255],
            ..Style::default()
        };
        let lit = Shape::Spotlight {
            rect: Rect::new(0., 0., 10., 10.),
            form: Form::Rectangle,
            shade: USUAL_SHADE,
        };
        let hidden = Shape::Mosaic {
            rect: Rect::new(20., 20., 10., 10.),
            block: 5.,
        };
        let items = [
            Annotation {
                id: 1,
                shape: lit,
                style,
            },
            Annotation {
                id: 2,
                shape: hidden,
                style,
            },
        ];
        let image = flatten(&base, &items).unwrap();
        assert_eq!(image.pixel(5, 5), Some([255; 4]));
        assert_eq!(image.pixel(25, 25), image.pixel(35, 35));
        assert!(image.pixel(25, 25).unwrap()[0] < 200);
    }

    #[test]
    fn a_rectangle_colors_its_line_and_leaves_the_inside() {
        let shape = Shape::Rectangle {
            rect: Rect::new(10., 10., 40., 40.),
            radius: 0.,
        };
        let image = flatten(&white(60, 60), &[item(shape, RED)]).unwrap();
        assert_eq!(image.pixel(10, 30), Some([255, 0, 0, 255]));
        assert_eq!(image.pixel(30, 30), Some([255; 4]));
        assert_eq!(image.pixel(2, 2), Some([255; 4]));
    }

    #[test]
    fn every_shape_stays_inside_its_bounds() {
        let (a, b) = (Point::new(60., 70.), Point::new(130., 110.));
        let rect = Rect::from_corners(a, b);
        let points = vec![a, Point::new(90., 60.), b];
        let line = |bend| Shape::Line {
            from: a,
            to: b,
            bend,
        };
        let arrow = |bend| Shape::Arrow {
            from: a,
            to: b,
            bend,
        };
        let shapes = [
            Shape::Rectangle { rect, radius: 8. },
            Shape::Ellipse { rect },
            line(0.),
            line(0.4),
            arrow(0.),
            arrow(-0.6),
            Shape::Pen {
                points: points.clone(),
            },
            Shape::Highlighter { points },
            Shape::Text {
                at: a,
                text: "Snipeek 贴图".into(),
                size: 18.,
                background: true,
                font: Font::default(),
            },
            Shape::Step {
                at: a,
                number: 12,
                size: 30.,
            },
            Shape::Magnifier {
                source: a,
                lens: b,
                radius: 30.,
                zoom: 2.,
            },
        ];
        let base = white(200, 200);
        let double = Style {
            double: true,
            ..RED
        };
        let broken = [Dash::Dashed, Dash::Dotted].map(|dash| Style { dash, ..double });
        let styles = [RED, double].into_iter().chain(broken);
        let all = styles.flat_map(|style| shapes.iter().map(move |shape| (shape.clone(), style)));
        for (shape, style) in all {
            let item = item(shape, style);
            // Drawn with room around it, the same mark must not grow.
            let bounds = item.bounds();
            let image = flatten(&base, std::slice::from_ref(&item)).unwrap();
            let mut touched = 0;
            for y in 0..200 {
                for x in 0..200 {
                    if image.pixel(x, y) != Some([255; 4]) {
                        touched += 1;
                        let point = Point::new(x as f32 + 0.5, y as f32 + 0.5);
                        assert!(grow(&bounds, 1.).contains(point), "{item:?} at {point:?}");
                    }
                }
            }
            assert!(touched > 20, "{item:?} draws next to nothing");
        }
    }

    #[test]
    fn an_arrow_has_one_head_or_two_and_its_line_can_be_broken() {
        let shape = |bend| Shape::Arrow {
            from: Point::new(20., 50.),
            to: Point::new(180., 50.),
            bend,
        };
        let drawn =
            |bend, style: Style| flatten(&white(200, 200), &[item(shape(bend), style)]).unwrap();
        // How many pixels of a column are red.
        let thick = |image: &Bitmap, x: u32| {
            let red = |y: &u32| image.pixel(x, *y).unwrap()[1] < 128;
            (0..200).filter(red).count()
        };
        let one = drawn(0., RED);
        assert!(thick(&one, 167) > 10 && thick(&one, 33) < 5);
        let two = drawn(
            0.,
            Style {
                double: true,
                ..RED
            },
        );
        assert!(thick(&two, 167) > 10 && thick(&two, 33) > 10);
        let broken = drawn(
            0.,
            Style {
                dash: Dash::Dashed,
                ..RED
            },
        );
        let gaps = (30..150).filter(|x| thick(&broken, *x) == 0).count();
        assert!((20..90).contains(&gaps), "{gaps} columns are empty");
        // Bent, it passes to the side of where it was.
        let bent = drawn(0.3, RED);
        assert!(bent.pixel(100, 98).unwrap()[1] < 128);
        assert_eq!(bent.pixel(100, 50), Some([255; 4]));
    }

    #[test]
    fn a_mark_fades_as_a_whole() {
        let shape = Shape::Rectangle {
            rect: Rect::new(10., 10., 40., 40.),
            radius: 0.,
        };
        let half = Style {
            color: [255, 0, 0, 128],
            filled: true,
            ..RED
        };
        let image = flatten(&white(60, 60), &[item(shape, half)]).unwrap();
        // The line lies over the filling, and is not darker for that.
        assert_eq!(image.pixel(10, 30), image.pixel(30, 30));
        assert_eq!(image.pixel(30, 30), Some([255, 127, 127, 255]));
    }

    #[test]
    fn mosaic_and_blur_remove_the_detail() {
        let base = stripes(64);
        let rect = Rect::new(8., 8., 40., 40.);
        for shape in [
            Shape::Mosaic { rect, block: 8. },
            Shape::Blur { rect, radius: 6. },
        ] {
            let image = flatten(&base, &[item(shape, RED)]).unwrap();
            let (a, b) = (
                image.pixel(20, 20).unwrap()[0],
                image.pixel(21, 20).unwrap()[0],
            );
            assert!(
                a.abs_diff(b) <= 20 && (100..156).contains(&a),
                "{a} next to {b}"
            );
            assert_eq!(image.pixel(2, 2), base.pixel(2, 2));
        }
    }

    #[test]
    fn a_mosaic_shows_the_same_blocks_wherever_it_starts() {
        let base = stripes(64);
        let at = |x| {
            let shape = Shape::Mosaic {
                rect: Rect::new(x, 0., 40., 40.),
                block: 7.,
            };
            flatten(&base, &[item(shape, RED)]).unwrap().pixel(20, 20)
        };
        assert_eq!(at(3.), at(5.));
    }

    #[test]
    fn a_lens_shows_the_source_under_its_middle() {
        let mut pixels = vec![255; 100 * 100 * 4];
        for y in 18..23 {
            for x in 18..23 {
                pixels[(y * 100 + x) * 4..][..3].copy_from_slice(&[0, 0, 255]);
            }
        }
        let base = Bitmap::new(100, 100, 1., pixels).unwrap();
        let shape = Shape::Magnifier {
            source: Point::new(20.5, 20.5),
            lens: Point::new(70., 70.),
            radius: 20.,
            zoom: 3.,
        };
        let image = flatten(&base, &[item(shape, RED)]).unwrap();
        assert_eq!(image.pixel(70, 70), Some([0, 0, 255, 255]));
        assert_eq!(image.pixel(80, 70), Some([255; 4]));
    }

    #[test]
    fn spotlights_darken_only_what_is_outside_all_of_them() {
        let spot = |x| {
            item(
                Shape::Spotlight {
                    rect: Rect::new(x, 10., 30., 30.),
                    form: Form::Rectangle,
                    shade: USUAL_SHADE,
                },
                RED,
            )
        };
        let image = flatten(&white(100, 60), &[spot(5.), spot(60.)]).unwrap();
        assert_eq!(image.pixel(20, 25), Some([255; 4]));
        assert_eq!(image.pixel(75, 25), Some([255; 4]));
        assert_eq!(image.pixel(48, 25), Some([115, 115, 115, 255]));
    }

    #[test]
    fn round_spotlights_are_dark_in_their_corners() {
        let spot = |rect, form, shade| item(Shape::Spotlight { rect, form, shade }, RED);
        let gray = |shade: u8| [255 - shade, 255 - shade, 255 - shade, 255];
        for form in [Form::Rounded, Form::Ellipse] {
            // Not on whole pixels, and partly off the picture.
            for rect in [
                Rect::new(20.4, 10.7, 80.3, 60.9),
                Rect::new(-20., 30.5, 70., 90.),
                Rect::new(40.2, 40.2, 5.1, 3.3),
            ] {
                let image = flatten(&white(120, 100), &[spot(rect, form, 200)]).unwrap();
                let (x, y) = (rect.x + rect.width / 2., rect.y + rect.height / 2.);
                assert_eq!(image.pixel(x as u32, y as u32), Some([255; 4]), "{rect:?}");
                assert_eq!(image.pixel(110, 5), Some(gray(200)));
                if rect.width > 50. {
                    let corner = (rect.right() as u32 - 1, rect.y as u32 + 1);
                    let corner = image.pixel(corner.0, corner.1);
                    assert_eq!(corner, Some(gray(200)), "{form:?} {rect:?}");
                }
            }
        }
    }

    #[test]
    fn spotlights_that_overlap_have_one_shade_without_seams() {
        let forms = [Form::Rectangle, Form::Rounded, Form::Ellipse];
        for (first, second) in forms
            .iter()
            .flat_map(|a| forms.iter().map(move |b| (*a, *b)))
        {
            let (a, b) = (
                Rect::new(10.3, 8.6, 70.5, 50.),
                Rect::new(45., 25.2, 60., 61.7),
            );
            let spot = |rect, form, shade| item(Shape::Spotlight { rect, form, shade }, RED);
            let items = [spot(a, first, 90), spot(b, second, 160)];
            let image = flatten(&white(120, 100), &items).unwrap();
            // As if the shade was one sheet from which the light cuts its outlines.
            let mut sheet = Pixmap::new(120, 100).unwrap();
            sheet.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 160));
            for (rect, form) in [(a, first), (b, second)] {
                let rect = whole(&rect);
                let outline = match form {
                    Form::Rectangle => PathBuilder::from_rect(skia(&rect).unwrap()),
                    Form::Rounded => rounded(&rect, SPOTLIGHT_RADIUS * image.scale).unwrap(),
                    Form::Ellipse => PathBuilder::from_oval(skia(&rect).unwrap()).unwrap(),
                };
                let light = Paint {
                    blend_mode: BlendMode::DestinationOut,
                    ..paint([0, 0, 0, 255])
                };
                let at = Transform::identity();
                sheet.fill_path(&outline, &light, FillRule::Winding, at, None);
            }
            for (index, pixel) in sheet.pixels().iter().enumerate() {
                let (x, y) = (index as u32 % 120, index as u32 / 120);
                let found = image.pixel(x, y).unwrap()[0];
                // A curve is not cut into the same steps everywhere.
                let off = found.abs_diff(255 - pixel.alpha());
                assert!(
                    off <= 20,
                    "{first:?} {second:?} at {x} {y}: {found} for {}",
                    255 - pixel.alpha()
                );
            }
        }
    }

    #[test]
    fn a_shade_in_one_piece_is_the_same() {
        let base = white(120, 100);
        let spot = |form| Shape::Spotlight {
            rect: Rect::new(20., 10., 70., 60.),
            form,
            shade: 90,
        };
        // There is nothing to join around a rectangle.
        let plain = shade(&base, &[spot(Form::Rectangle)], true).unwrap();
        assert_eq!((plain.plain.is_empty(), plain.edges.len()), (false, 0));
        let one = shade(&base, &[spot(Form::Ellipse)], true).unwrap();
        assert_eq!((one.plain.len(), one.edges.len()), (0, 1));
        let sheet = &one.edges[0].image;
        let pieces = flatten(&base, &[item(spot(Form::Ellipse), RED)]).unwrap();
        for (x, y) in [(0, 0), (119, 99), (21, 11), (55, 40), (88, 12), (20, 40)] {
            let (dark, seen) = (sheet.pixel(x, y).unwrap(), pieces.pixel(x, y).unwrap());
            assert!((255 - dark[3]).abs_diff(seen[0]) <= 20, "{x} {y}");
        }
    }

    #[test]
    fn the_shade_leaves_out_every_lit_part_once() {
        let area = Rect::new(0., 0., 100., 50.);
        let lit = [
            Rect::new(10., 10., 30., 20.),
            Rect::new(30., 20., 100., 10.),
        ];
        let parts = shaded_parts(area, &lit);
        for y in 0..50 {
            for x in 0..100 {
                let point = Point::new(x as f32 + 0.5, y as f32 + 0.5);
                let covers = parts.iter().filter(|part| part.contains(point)).count();
                let expected = usize::from(!lit.iter().any(|rect| rect.contains(point)));
                assert_eq!(covers, expected, "at {point:?}");
            }
        }
    }

    #[test]
    fn marks_outside_the_image_are_left_out() {
        let shape = Shape::Mosaic {
            rect: Rect::new(500., 500., 40., 40.),
            block: 8.,
        };
        assert!(sprite(&white(60, 60), &item(shape, RED)).is_none());
    }
}

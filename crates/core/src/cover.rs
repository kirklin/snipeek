//! Puts other words over the text of a picture so that they look like what was there: of the same
//! size, color and thickness, at the same place, on what is behind them.

use std::collections::HashMap;

use tiny_skia::Pixmap;

use crate::annotation::{Color, union};
use crate::blocks::{Page, size_of, tidy};
use crate::render::{Sprite, readable_on};
use crate::text::{self, Font, LINE_HEIGHT, Thickness};
use crate::{Bitmap, Rect};

/// How different a color may be from the paper and still be taken for it.
const TOLERANCE: i32 = 14;

/// How different the paper itself may look from one pixel to the next.
const GRAIN: i32 = 6;

/// How a paragraph looks, and where there is room for another text.
#[derive(Clone, Debug)]
pub struct Look {
    /// The size of the letters in pixels.
    size: f32,
    thickness: Thickness,
    ink: Color,
    align: Align,
    /// The top of the first line, as high as lines are when they are drawn.
    top: f32,
    /// From one line to the next.
    pitch: f32,
    lines: Vec<Line>,
    /// All letters of the paragraph, and the same with what is free around it.
    area: Rect,
    room: Rect,
}

#[derive(Clone, Debug)]
struct Line {
    /// Where the letters are, to the pixel.
    letters: Rect,
    /// What has to be covered so that nothing of them is left.
    cover: Rect,
    paper: Paper,
}

/// What is behind a line.
#[derive(Clone, Debug, PartialEq)]
enum Paper {
    Plain(Color),
    /// The colors along the upper and the lower edge of a picture or a gradient, which goes on from
    /// one to the other.
    Mixed(Vec<[f32; 3]>, Vec<[f32; 3]>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

impl Line {
    fn new(image: &Bitmap, rect: &Rect, size: f32) -> Self {
        let main = main_color(image, rect, |_, _, _| true).unwrap_or([255; 4]);
        let cover = grown(image, rect, main, (size * 0.4).ceil());
        let paper = match is_plain(image, &cover, main) {
            true => Paper::Plain(main),
            false => Paper::Mixed(
                edge(image, &cover, true, size),
                edge(image, &cover, false, size),
            ),
        };
        Self {
            letters: *rect,
            cover,
            paper,
        }
    }

    /// What was at a place before something was written there.
    fn paper_at(&self, x: u32, y: u32) -> Color {
        match &self.paper {
            Paper::Plain(color) => *color,
            Paper::Mixed(above, below) => {
                let column = (x as usize).saturating_sub(self.cover.x as usize);
                let column = column.min(above.len().saturating_sub(1));
                let share = (y as f32 + 0.5 - self.cover.y) / self.cover.height;
                let mix = |channel: usize| {
                    let (a, b) = (above[column][channel], below[column][channel]);
                    (a + (b - a) * share).round() as u8
                };
                [mix(0), mix(1), mix(2), 255]
            }
        }
    }

    /// The rest of a line that begins with the dot of an item, which stays as it is.
    fn after_dot(&self, image: &Bitmap, size: f32) -> Option<Rect> {
        let cover = &self.cover;
        let mut columns: Vec<Option<(u32, u32)>> = vec![None; cover.width as usize];
        each_pixel(image, cover, |x, y, pixel| {
            if distance(pixel, self.paper_at(x, y)) > TOLERANCE * 2 {
                let rows = &mut columns[(x - cover.x as u32) as usize];
                let (top, bottom) = rows.unwrap_or((y, y));
                *rows = Some((top.min(y), bottom.max(y)));
            }
        });
        let start = columns.iter().position(Option::is_some)?;
        let end = start + columns[start..].iter().position(Option::is_none)?;
        let next = end + columns[end..].iter().position(Option::is_some)?;
        let rows = columns[start..end].iter().flatten();
        let (top, bottom) = rows.fold((u32::MAX, 0), |(top, bottom), (first, last)| {
            (top.min(*first), bottom.max(*last))
        });
        let is_dot = (end - start) as f32 <= size * 0.5 && ((bottom - top) as f32) < size * 0.5;
        let is_apart = (next - end) as f32 >= size * 0.3;
        // Quotation marks are as small, but stand higher.
        let middle = (top + bottom) as f32 / 2. - cover.y;
        let is_level = middle > cover.height * 0.3 && middle < cover.height * 0.75;
        (is_dot && is_apart && is_level).then(|| {
            let from = cover.x + next as f32;
            Rect::new(
                from,
                self.letters.y,
                cover.right() - from,
                self.letters.height,
            )
        })
    }

    /// How far the letters are from what is behind them. A few odd pixels do not count.
    fn count_distances(&self, image: &Bitmap, counts: &mut [u32; 256]) {
        each_pixel(image, &self.cover, |x, y, pixel| {
            counts[distance(pixel, self.paper_at(x, y)) as usize] += 1;
        });
    }

    fn find_letters(&mut self, image: &Bitmap, far: i32) {
        let mut found: Option<(u32, u32, u32, u32)> = None;
        each_pixel(image, &self.cover, |x, y, pixel| {
            if distance(pixel, self.paper_at(x, y)) > (far / 2).max(TOLERANCE) {
                let (left, top, right, bottom) = found.unwrap_or((x, y, x, y));
                found = Some((left.min(x), top.min(y), right.max(x), bottom.max(y)));
            }
        });
        if let Some((left, top, right, bottom)) = found {
            let (width, height) = (right - left + 1, bottom - top + 1);
            self.letters = Rect::new(left as f32, top as f32, width as f32, height as f32);
        }
    }
}

/// Looks at every paragraph of a page.
pub fn study(image: &Bitmap, page: &Page) -> Vec<Look> {
    let count = page.blocks.len();
    let mut looks: Vec<Look> = (0..count).map(|block| look(image, page, block)).collect();
    let areas: Vec<Rect> = looks.iter().map(|look| look.area).collect();
    let free: Vec<Free> = looks
        .iter()
        .enumerate()
        .map(|(block, look)| free(image, look, &areas, block))
        .collect();
    let aligned: Vec<Align> = (0..count)
        .map(|block| align(&looks, &free, block))
        .collect();
    for (block, look) in looks.iter_mut().enumerate() {
        look.align = aligned[block];
        let margin = look.size * 0.4;
        let side = |free: f32, other: Option<usize>, meets: Align| match other {
            // The text there may grow in this direction as well.
            Some(other) if aligned[other] != meets => (free / 2. - margin / 2.).max(0.),
            _ => (free - margin).max(0.),
        };
        let left = side(free[block].left, free[block].at_left, Align::Right);
        let right = side(free[block].right, free[block].at_right, Align::Left);
        let down = (free[block].down - margin).max(0.);
        let area = look.area;
        look.room = Rect::new(
            area.x - left,
            area.y,
            area.width + left + right,
            area.height + down,
        );
    }
    looks
}

fn look(image: &Bitmap, page: &Page, block: usize) -> Look {
    let own = &page.lines[page.blocks[block].clone()];
    let rects: Vec<Rect> = own.iter().map(|line| line.rect).collect();
    let texts: Vec<&str> = own.iter().map(|line| line.text.as_str()).collect();
    let (longest, _) = rects
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.width.total_cmp(&b.width))
        .expect("a paragraph has lines");
    let mut size = size_of(&own[longest]);
    let mut lines: Vec<Line> = rects
        .iter()
        .map(|rect| Line::new(image, rect, size))
        .collect();
    if let Some(rest) = lines[0].after_dot(image, size) {
        lines[0] = Line::new(image, &rest, size);
    }
    let mut counts = [0; 256];
    for line in &lines {
        line.count_distances(image, &mut counts);
    }
    let far = farthest(&counts);
    let mut inks = Inks::default();
    for line in &mut lines {
        line.find_letters(image, far);
        inks.add(image, &line.cover, |x, y, pixel| {
            distance(pixel, line.paper_at(x, y)) > far * 7 / 10
        });
    }
    let behind = lines[0].paper_at(lines[0].cover.x as u32, lines[0].cover.y as u32);
    let ink = inks
        .most()
        .filter(|_| far > 40)
        .unwrap_or_else(|| readable_on(behind));

    // How high the letters are tells more than the box around them, and more than their width, as
    // the space between them differs from font to font.
    let drawn = |index: usize| text::ink(texts[index], 100., Font::default());
    if let Some(drawn) = drawn(longest)
        && far > 40
    {
        let by_height = 100. * lines[longest].letters.height / drawn.height.max(1.);
        size = size.clamp(by_height * 0.97, by_height * 1.03);
    }
    let top_of = |index: usize| {
        let middle = drawn(index).map_or(LINE_HEIGHT / 2., |ink| (ink.y + ink.height / 2.) / 100.);
        let letters = &lines[index].letters;
        letters.y + letters.height / 2. - middle * size
    };
    let last = lines.len() - 1;
    let top = top_of(0);
    let pitch = match last {
        0 => size * LINE_HEIGHT,
        _ => (top_of(last) - top) / last as f32,
    };
    let thickness = match far > 40 {
        true => thickness(image, texts[longest], &lines[longest], far, size),
        false => Thickness::Plain,
    };
    let letters = lines.iter().map(|line| line.letters);
    let area = letters.reduce(|all, line| union(&all, &line));
    let area = area.unwrap_or_default();
    Look {
        size,
        thickness,
        ink,
        align: Align::Left,
        top,
        pitch,
        lines,
        area,
        room: area,
    }
}

/// Whether letters are plain or bold, by how much of the area they fill.
fn thickness(image: &Bitmap, text: &str, line: &Line, far: i32, size: f32) -> Thickness {
    let mut filled = 0.;
    each_pixel(image, &line.cover, |x, y, pixel| {
        filled += (distance(pixel, line.paper_at(x, y)) as f32 / far as f32).min(1.);
    });
    let plain = Thickness::Plain.amount(text, size);
    let bold = Thickness::Bold.amount(text, size);
    // Chinese letters are drawn thicker elsewhere than here, light ones on dark most of all.
    let wide = text.chars().filter(|letter| *letter >= '\u{2E80}').count();
    let least = if wide * 2 > text.chars().count() {
        1.3
    } else {
        0.8
    };
    match filled > plain + (bold - plain) * least && bold > plain {
        true => Thickness::Bold,
        false => Thickness::Plain,
    }
}

/// How far it is around a paragraph to the next thing, and which paragraph that is.
#[derive(Clone, Copy, Debug, Default)]
struct Free {
    left: f32,
    right: f32,
    down: f32,
    at_left: Option<usize>,
    at_right: Option<usize>,
}

fn free(image: &Bitmap, look: &Look, areas: &[Rect], own: usize) -> Free {
    let area = look.area;
    let covers = look.lines.iter().map(|line| line.cover);
    let cover = covers
        .reduce(|all, line| union(&all, &line))
        .unwrap_or(area);
    let (width, height) = (image.width as f32, image.height as f32);
    let others = || {
        let is_other = move |(block, _): &(usize, &Rect)| *block != own;
        areas.iter().enumerate().filter(is_other)
    };
    let beside = |other: &Rect| other.y < area.bottom() && other.bottom() > area.y;
    let right = others()
        .filter(|(_, other)| beside(other) && other.x >= area.right() - 1.)
        .min_by(|(_, a), (_, b)| a.x.total_cmp(&b.x));
    let left = others()
        .filter(|(_, other)| beside(other) && other.right() <= area.x + 1.)
        .max_by(|(_, a), (_, b)| a.right().total_cmp(&b.right()));
    let under = others()
        .filter(|(_, other)| other.x < area.right() && other.right() > area.x)
        .filter(|(_, other)| other.y >= area.bottom() - 1.)
        .map(|(_, other)| other.y)
        .fold(height, f32::min);
    // Paper goes on where a pixel looks like the one before it.
    let goes_on = |x: f32, y: f32, before: (f32, f32)| {
        let last = image.pixel((x + before.0) as u32, (y + before.1) as u32);
        let own = image.pixel(x as u32, y as u32);
        let is_paper = |own| match look.lines[0].paper {
            Paper::Plain(paper) => distance(own, paper) <= GRAIN,
            Paper::Mixed(..) => true,
        };
        own.zip(last)
            .is_some_and(|(own, last)| distance(own, last) <= GRAIN && is_paper(own))
    };
    let column = |x: f32, step: f32| {
        let rows = area.y.max(0.) as u32..area.bottom().min(height) as u32;
        rows.step_by(2).all(|y| goes_on(x, y as f32, (-step, 0.)))
    };
    let row = |y: f32| {
        let columns = area.x.max(0.) as u32..area.right().min(width) as u32;
        columns.step_by(2).all(|x| goes_on(x as f32, y, (0., -1.)))
    };
    let until = |from: f32, to: f32, step: f32, is_free: &dyn Fn(f32) -> bool| {
        let mut at = from;
        while (to - at) * step > 0. && is_free(at) {
            at += step;
        }
        at
    };
    let to_right = right.map_or(width, |(_, other)| other.x);
    let to_left = left.map_or(-1., |(_, other)| other.right() - 1.);
    let free_right = until(cover.right(), to_right, 1., &|x| column(x, 1.));
    let free_left = until(cover.x - 1., to_left, -1., &|x| column(x, -1.));
    let free_down = until(cover.bottom(), under, 1., &row);
    // Something else, such as the edge of a button, may come before the next text. Around that is
    // what has to be covered.
    let is_next = |edge: f32, at: f32| (edge - at).abs() < 6.;
    Free {
        right: (free_right - area.right()).max(0.),
        left: (area.x - 1. - free_left).max(0.),
        down: (free_down - area.bottom()).max(0.),
        at_right: right
            .filter(|_| is_next(to_right, free_right))
            .map(|(block, _)| block),
        at_left: left
            .filter(|_| is_next(to_left, free_left))
            .map(|(block, _)| block),
    }
}

fn align(looks: &[Look], free: &[Free], block: usize) -> Align {
    let look = &looks[block];
    let slack = (look.size * 0.15).max(3.);
    let left = |rect: &Rect| rect.x;
    let center = |rect: &Rect| rect.x + rect.width / 2.;
    let right = |rect: &Rect| rect.right();
    if look.lines.len() > 1 {
        let spread = |side: fn(&Rect) -> f32| {
            let sides = look.lines.iter().map(|line| side(&line.letters));
            let (least, most) = sides.fold((f32::MAX, f32::MIN), |(least, most), at| {
                (least.min(at), most.max(at))
            });
            most - least
        };
        let (left, center, right) = (spread(left), spread(center), spread(right));
        return match () {
            _ if left <= slack * 2. => Align::Left,
            _ if center <= slack * 2. => Align::Center,
            _ if right <= slack * 2. => Align::Right,
            _ => Align::Left,
        };
    }
    // Others above and below stand on the same line, or around the same middle.
    let area = look.area;
    let alike = |side: fn(&Rect) -> f32| {
        let near = look.size * 12.;
        looks
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != block)
            .filter(|(_, other)| (other.area.y - area.y).abs() < near)
            .filter(|(_, other)| (other.area.width - area.width).abs() > slack)
            .filter(|(_, other)| (side(&other.area) - side(&area)).abs() < slack)
            .count()
    };
    let (lefts, centers, rights) = (alike(left), alike(center), alike(right));
    let Free {
        left: before,
        right: after,
        at_left,
        at_right,
        ..
    } = free[block];
    let is_centered = at_left.is_none()
        && at_right.is_none()
        && (before - after).abs() <= slack * 2. + before.max(after) * 0.05;
    match () {
        _ if is_centered && centers >= lefts => Align::Center,
        _ if rights > lefts => Align::Right,
        _ if lefts > 0 => Align::Left,
        _ if centers > 1 && centers > rights => Align::Center,
        _ if is_centered => Align::Center,
        _ => Align::Left,
    }
}

/// A text as it will be written.
struct Fitted {
    size: f32,
    pitch: f32,
    lines: Vec<(String, f32)>,
}

impl Fitted {
    /// Whether a line ends in the middle of a word, as where that is wider than all of the room.
    fn cuts_words(&self, text: &str) -> bool {
        let is_letter = |letter: char| letter.is_alphanumeric() && letter < '\u{2E80}';
        self.lines.windows(2).any(|pair| {
            let end = pair[0].0.rsplit(|letter| !is_letter(letter)).next();
            let start = pair[1].0.split(|letter| !is_letter(letter)).next();
            match (end, start) {
                (Some(end), Some(start)) if !end.is_empty() && !start.is_empty() => {
                    text.contains(&format!("{end}{start}"))
                }
                _ => false,
            }
        })
    }
}

/// Makes a text fit: with as many lines as there were, then with more if there is room below, then
/// smaller, and in the end cut short.
fn fit(look: &Look, text: &str) -> Fitted {
    let count = look.lines.len();
    let width = match look.align {
        // Lines of a paragraph do not run on into what is empty beside it.
        _ if count > 1 => look.area.width + look.size * 0.5,
        Align::Left => look.room.right() - look.area.x,
        Align::Right => look.area.right() - look.room.x,
        Align::Center => {
            let sides = (look.area.x - look.room.x).min(look.room.right() - look.area.right());
            look.area.width + sides * 2.
        }
    };
    let at = |share: f32| {
        let size = look.size * share;
        let pitch = (look.pitch * share).max(size * 1.2);
        Fitted {
            size,
            pitch,
            lines: look.thickness.lines(text, size, width.max(size)),
        }
    };
    let own = look.pitch * (count - 1) as f32;
    let is_within = |fitted: &Fitted, more: f32| {
        !fitted.cuts_words(text)
            && fitted.pitch * (fitted.lines.len().saturating_sub(1)) as f32 <= own + more + 1.
    };
    let below = look.room.height - look.area.height;
    let tries = [
        (100, 80, 0.),
        (100, 80, below),
        (80, 56, 0.),
        (80, 56, below),
    ];
    for (from, to, more) in tries {
        for share in (to..=from).rev().step_by(4) {
            let fitted = at(share as f32 / 100.);
            if is_within(&fitted, more) {
                return fitted;
            }
        }
    }
    let mut fitted = at(0.56);
    let fits = |fitted: &Fitted| fitted.pitch * (fitted.lines.len() - 1) as f32 <= own + 1.;
    while fitted.lines.len() > 1 && !fits(&fitted) {
        fitted.lines.pop();
    }
    if let Some((line, _)) = fitted.lines.last_mut() {
        while look
            .thickness
            .lines(&format!("{line}…"), fitted.size, width)
            .len()
            > 1
        {
            if line.pop().is_none() {
                break;
            }
        }
        line.push('…');
    }
    if let Some(last) = fitted.lines.pop() {
        let again = look.thickness.lines(&last.0, fitted.size, f32::MAX);
        fitted.lines.extend(again);
    }
    fitted
}

/// The paragraph of a picture written anew, to lay over it.
pub fn cover(image: &Bitmap, look: &Look, text: &str) -> Option<Sprite> {
    let text = tidy(text);
    if text.is_empty() {
        return None;
    }
    let fitted = fit(look, &text);
    let area = look.area;
    // Smaller letters stand in the middle of where the larger ones were.
    let top = look.top + (look.size - fitted.size) * LINE_HEIGHT / 2.;
    let places: Vec<(f32, f32)> = fitted
        .lines
        .iter()
        .enumerate()
        .map(|(row, (_, width))| {
            // Letters begin a little after their place does.
            let beside = fitted.size * 0.05;
            let x = match look.align {
                Align::Left => area.x - beside,
                Align::Center => area.x + (area.width - width) / 2.,
                Align::Right => area.right() + beside - width,
            };
            (x, top + fitted.pitch * row as f32)
        })
        .collect();
    let written = places
        .iter()
        .zip(&fitted.lines)
        .map(|((x, y), (_, width))| {
            let beyond = fitted.size * 0.2;
            let height = fitted.size * LINE_HEIGHT;
            Rect::new(
                x - beyond,
                y - beyond,
                width + beyond * 2.,
                height + beyond * 2.,
            )
        });
    let whole = Rect::new(0., 0., image.width as f32, image.height as f32);
    let covers = look.lines.iter().map(|line| line.cover);
    let all = written
        .chain(covers)
        .fold(area, |all, part| union(&all, &part));
    let (left, top) = (all.x.max(0.).floor(), all.y.max(0.).floor());
    let right = all.right().min(whole.width).ceil();
    let bottom = all.bottom().min(whole.height).ceil();
    if right <= left || bottom <= top {
        return None;
    }
    let mut target = Pixmap::new((right - left) as u32, (bottom - top) as u32)?;
    for line in &look.lines {
        wipe(&mut target, line, (left, top));
    }
    for ((x, y), (line, _)) in places.iter().zip(&fitted.lines) {
        let at = (x - left, y - top);
        look.thickness
            .draw(&mut target, line, fitted.size, at, look.ink);
    }
    let (width, height) = (target.width(), target.height());
    Some(Sprite {
        x: left as i32,
        y: top as i32,
        image: Bitmap::new(width, height, image.scale, target.take()).ok()?,
    })
}

/// Lays sprites into a picture.
pub fn lay<'a>(image: &Bitmap, sprites: impl IntoIterator<Item = &'a Sprite>) -> Bitmap {
    let mut pixels = image.pixels.to_vec();
    let (width, height) = (image.width as i32, image.height as i32);
    for sprite in sprites {
        let source = &sprite.image;
        for row in 0..source.height as i32 {
            let y = sprite.y + row;
            if !(0..height).contains(&y) {
                continue;
            }
            for column in 0..source.width as i32 {
                let x = sprite.x + column;
                if !(0..width).contains(&x) {
                    continue;
                }
                let from = (row * source.width as i32 + column) as usize * 4;
                let over = &source.pixels[from..from + 4];
                let to = (y * width + x) as usize * 4;
                let keep = 255 - u32::from(over[3]);
                for (under, over) in pixels[to..to + 4].iter_mut().zip(over) {
                    let kept = (u32::from(*under) * keep + 127) / 255;
                    *under = (kept + u32::from(*over)).min(255) as u8;
                }
            }
        }
    }
    let covered = Bitmap {
        pixels: pixels.into(),
        ..image.clone()
    };
    covered.lit_like(image, (0, 0), &[])
}

/// Covers a line with what is behind it.
fn wipe(target: &mut Pixmap, line: &Line, (left, top): (f32, f32)) {
    let cover = &line.cover;
    let row_width = target.width() as usize;
    let pixels = target.data_mut();
    for y in cover.y as u32..cover.bottom() as u32 {
        for x in cover.x as u32..cover.right() as u32 {
            let (column, row) = (x as usize - left as usize, y as usize - top as usize);
            let start = (row * row_width + column) * 4;
            pixels[start..start + 4].copy_from_slice(&line.paper_at(x, y));
        }
    }
}

/// The colors along the upper or lower edge of an area, without what is only in a few columns.
fn edge(image: &Bitmap, area: &Rect, is_upper: bool, size: f32) -> Vec<[f32; 3]> {
    let y = match is_upper {
        true => area.y,
        false => area.bottom() - 1.,
    };
    let columns = area.x as u32..area.right() as u32;
    let colors: Vec<[f32; 3]> = columns
        .map(|x| {
            let [red, green, blue, _] = image.pixel(x, y as u32).unwrap_or_default();
            [red, green, blue].map(f32::from)
        })
        .collect();
    let reach = (size * 0.3) as usize + 1;
    let mut sums = vec![[0.; 3]];
    for color in &colors {
        let last = sums[sums.len() - 1];
        sums.push([last[0] + color[0], last[1] + color[1], last[2] + color[2]]);
    }
    let width = colors.len();
    (0..width)
        .map(|at| {
            // As far to one side as to the other, or the ends would be of another color.
            let reach = reach.min(at).min(width - 1 - at);
            let (from, to) = (at - reach, at + reach + 1);
            let count = (to - from) as f32;
            [0, 1, 2].map(|channel| (sums[to][channel] - sums[from][channel]) / count)
        })
        .collect()
}

fn distance(a: [u8; 4], b: [u8; 4]) -> i32 {
    let far = |channel: usize| i32::from(a[channel].abs_diff(b[channel]));
    far(0).max(far(1)).max(far(2))
}

fn each_pixel(image: &Bitmap, area: &Rect, mut see: impl FnMut(u32, u32, [u8; 4])) {
    let (left, top) = (area.x.max(0.) as u32, area.y.max(0.) as u32);
    let right = (area.right().max(0.) as u32).min(image.width);
    let bottom = (area.bottom().max(0.) as u32).min(image.height);
    for y in top..bottom {
        for x in left..right {
            if let Some(pixel) = image.pixel(x, y) {
                see(x, y, pixel);
            }
        }
    }
}

/// Counts colors. Those that are nearly the same count together.
#[derive(Default)]
struct Inks(HashMap<[u8; 3], (u32, [u32; 3])>);

impl Inks {
    fn add(&mut self, image: &Bitmap, area: &Rect, is_wanted: impl Fn(u32, u32, [u8; 4]) -> bool) {
        each_pixel(image, area, |x, y, pixel| {
            if is_wanted(x, y, pixel) {
                let group = [pixel[0] >> 4, pixel[1] >> 4, pixel[2] >> 4];
                let (count, sum) = self.0.entry(group).or_default();
                *count += 1;
                for (sum, channel) in sum.iter_mut().zip(pixel) {
                    *sum += u32::from(channel);
                }
            }
        });
    }

    fn most(self) -> Option<Color> {
        let most = self
            .0
            .into_values()
            .max_by_key(|(count, sum)| (*count, *sum));
        let (count, sum) = most?;
        let mean = sum.map(|sum| ((sum + count / 2) / count) as u8);
        Some([mean[0], mean[1], mean[2], 255])
    }
}

fn main_color(
    image: &Bitmap,
    area: &Rect,
    is_wanted: impl Fn(u32, u32, [u8; 4]) -> bool,
) -> Option<Color> {
    let mut inks = Inks::default();
    inks.add(image, area, is_wanted);
    inks.most()
}

fn farthest(counts: &[u32; 256]) -> i32 {
    let odd = counts.iter().sum::<u32>() / 200;
    let mut seen = 0;
    let far = counts.iter().enumerate().rev().find(|(_, count)| {
        seen += **count;
        seen > odd
    });
    far.map_or(0, |(far, _)| far as i32)
}

/// The box of a line made larger until no letter reaches over its edge.
fn grown(image: &Bitmap, rect: &Rect, paper: Color, reach: f32) -> Rect {
    let (mut left, mut top) = ((rect.x - 1.).floor(), (rect.y - 1.).floor());
    let (mut right, mut bottom) = ((rect.right() + 1.).ceil(), (rect.bottom() + 1.).ceil());
    let limit = Rect::new(
        rect.x - reach,
        rect.y - reach,
        rect.width + reach * 2.,
        rect.height + reach * 2.,
    );
    // The line under a row of a table is as even as paper, but of another color.
    for _ in 0..3 {
        let is_other = |y: f32| {
            let mut other = true;
            each_pixel(
                image,
                &Rect::new(left, y, right - left, 1.),
                |_, _, pixel| {
                    other &= distance(pixel, paper) > GRAIN;
                },
            );
            other
        };
        top += f32::from(is_other(top) && !is_other(top + 3.));
        bottom -= f32::from(is_other(bottom - 1.) && !is_other(bottom - 4.));
    }
    // Along an edge without letters no pixel differs much from the one before it.
    let is_clean = |area: Rect| {
        let (mut last, mut jumps, mut all) = (None, 0, 0);
        each_pixel(image, &area, |_, _, pixel| {
            jumps += i32::from(last.is_some_and(|last| distance(pixel, last) > GRAIN));
            all += 1;
            last = Some(pixel);
        });
        jumps * 100 <= all
    };
    while top > limit.y && !is_clean(Rect::new(left, top, right - left, 1.)) {
        top -= 1.;
    }
    while bottom < limit.bottom() && !is_clean(Rect::new(left, bottom - 1., right - left, 1.)) {
        bottom += 1.;
    }
    while left > limit.x && !is_clean(Rect::new(left, top, 1., bottom - top)) {
        left -= 1.;
    }
    while right < limit.right() && !is_clean(Rect::new(right - 1., top, 1., bottom - top)) {
        right += 1.;
    }
    let whole = Rect::new(0., 0., image.width as f32, image.height as f32);
    Rect::new(left, top, right - left, bottom - top).intersect(&whole)
}

/// Whether there is one color along the edges of an area.
fn is_plain(image: &Bitmap, area: &Rect, paper: Color) -> bool {
    let (mut same, mut all) = (0, 0);
    let edges = [
        Rect::new(area.x, area.y, area.width, 1.),
        Rect::new(area.x, area.bottom() - 1., area.width, 1.),
        Rect::new(area.x, area.y, 1., area.height),
        Rect::new(area.right() - 1., area.y, 1., area.height),
    ];
    for edge in edges {
        each_pixel(image, &edge, |_, _, pixel| {
            all += 1;
            same += i32::from(distance(pixel, paper) <= 3);
        });
    }
    same * 10 >= all * 8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::{Annotation, Shape, Style};
    use crate::ocr::{TextLine, Unit, split_units};
    use crate::{Point, render};

    const PAPER: Color = [246, 248, 250, 255];
    const INK: Color = [31, 35, 40, 255];

    /// A picture whose colors go from one side to the other, and what is written on it.
    fn picture(from: Color, to: Color, texts: &[(f32, f32, f32, &str)]) -> (Bitmap, Page) {
        let (width, height) = (800, 300);
        let mut pixels = Vec::new();
        for _ in 0..height {
            for x in 0..width {
                let share = x as f32 / width as f32;
                let mix = |channel: usize| {
                    let (a, b) = (f32::from(from[channel]), f32::from(to[channel]));
                    (a + (b - a) * share).round() as u8
                };
                pixels.extend([mix(0), mix(1), mix(2), 255]);
            }
        }
        let base = Bitmap::new(width, height, 2., pixels).unwrap();
        let ink = if from[0] > 128 { INK } else { [255; 4] };
        let marks: Vec<Annotation> = texts
            .iter()
            .enumerate()
            .map(|(id, (x, y, size, text))| Annotation {
                id: id as u64,
                shape: Shape::Text {
                    at: Point::new(*x, *y),
                    text: (*text).into(),
                    size: *size,
                    background: false,
                    font: Font::default(),
                },
                style: Style {
                    color: ink,
                    ..Style::default()
                },
            })
            .collect();
        let lines = texts.iter().map(|(x, y, size, text)| {
            let ink = text::ink(text, *size, Font::default()).unwrap();
            let width = |text: &str| text::measure(text, *size, Font::default()).0;
            let units = split_units(text).into_iter().map(|(start, end)| {
                let (left, long) = (width(&text[..start]), width(&text[start..end]));
                let rect = Rect::new(x + left, y + ink.y, long, ink.height);
                Unit { start, end, rect }
            });
            TextLine {
                text: (*text).into(),
                rect: Rect::new(x + ink.x - 2., y + ink.y, ink.width + 4., ink.height),
                units: units.collect(),
            }
        });
        let page = Page::new(lines.collect());
        (render::flatten(&base, &marks).unwrap(), page)
    }

    fn is_near(a: f32, b: f32, slack: f32) -> bool {
        (a - b).abs() <= slack
    }

    #[test]
    fn a_text_is_seen_as_it_was_written() {
        let texts = [
            (40., 30., 28., "Choose how to hear from us"),
            (40., 120., 48., "通知设置"),
        ];
        let (image, page) = picture(PAPER, PAPER, &texts);
        for (look, (x, y, size, text)) in study(&image, &page).iter().zip(texts) {
            assert!(
                is_near(look.size, size, size * 0.06),
                "{text}: {}",
                look.size
            );
            assert!(is_near(look.top, y, 2.), "{text}: {}", look.top);
            assert!(is_near(look.area.x, x, 4.), "{text}: {}", look.area.x);
            assert!(distance(look.ink, INK) < 12, "{text}: {:?}", look.ink);
            assert_eq!(look.lines[0].paper, Paper::Plain(PAPER));
        }
    }

    #[test]
    fn nothing_is_left_of_the_first_text() {
        let texts = [(40., 40., 30., "A rather long line of typography")];
        let dark = [30, 41, 59, 255];
        for (from, to) in [(PAPER, PAPER), (dark, dark), (dark, [124, 58, 237, 255])] {
            let (image, page) = picture(from, to, &texts);
            let (empty, _) = picture(from, to, &[]);
            let look = &study(&image, &page)[0];
            let covered = lay(&image, &cover(&image, look, "短"));
            // Beyond the new text there is only what was behind the first one.
            let mut worst = 0;
            each_pixel(&empty, &Rect::new(90., 0., 700., 300.), |x, y, pixel| {
                worst = worst.max(distance(pixel, covered.pixel(x, y).unwrap()));
            });
            assert!(worst <= 4, "{from:?} to {to:?}: {worst}");
            let is_written = |x: u32| {
                (40..90).any(|y| {
                    distance(covered.pixel(x, y).unwrap(), empty.pixel(x, y).unwrap()) > 90
                })
            };
            assert!((40..70).any(is_written));
        }
    }

    #[test]
    fn a_longer_text_takes_what_room_there_is() {
        // Free to the right, and shut in between two others.
        let texts = [
            (40., 30., 28., "设置"),
            (40., 120., 28., "设置"),
            (120., 120., 28., "名称"),
        ];
        let (image, page) = picture(PAPER, PAPER, &texts);
        let looks = study(&image, &page);
        let long = "Notification settings";
        let (free, shut) = (fit(&looks[0], long), fit(&looks[1], long));
        assert!(is_near(free.size, looks[0].size, 0.1));
        assert_eq!(free.lines.len(), 1);
        assert!(shut.size < looks[1].size);
        let sprite = cover(&image, &looks[1], long).unwrap();
        assert!(sprite.x as f32 + sprite.image.width as f32 <= 200.);
        for look in &looks {
            let widest = fit(look, long)
                .lines
                .iter()
                .map(|(_, width)| *width)
                .fold(0., f32::max);
            let end = look.area.x + widest;
            assert!(end <= look.room.right() + 1., "{end} in {:?}", look.room);
        }
    }

    #[test]
    fn the_dot_of_an_item_stays() {
        let texts = [(40., 40., 30., "•  Mute this conversation")];
        let (image, page) = picture(PAPER, PAPER, &texts);
        let sprite = cover(&image, &study(&image, &page)[0], "静音").unwrap();
        assert_eq!(page.body(0), "Mute this conversation");
        assert!(sprite.x > 50, "{}", sprite.x);
    }
}

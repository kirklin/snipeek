//! Recognized text and where it stands in the image.

use serde::{Deserialize, Serialize};

use crate::{Point, Rect, sensitive};

/// A piece of a line with a place of its own: a Chinese character or a whole Latin word.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unit {
    /// Where the piece starts and ends in the text of its line, in bytes.
    pub start: usize,
    pub end: usize,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextLine {
    pub text: String,
    pub rect: Rect,
    pub units: Vec<Unit>,
}

/// A unit of a recognized text, by line and place in the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: usize,
    pub unit: usize,
}

/// Cuts a line into the pieces that get a place of their own.
pub fn split_units(text: &str) -> Vec<(usize, usize)> {
    let mut units: Vec<(usize, usize)> = Vec::new();
    let mut word: Option<usize> = None;
    for (index, letter) in text.char_indices() {
        let end = index + letter.len_utf8();
        if letter.is_whitespace() {
            units.extend(word.take().map(|start| (start, index)));
        } else if is_wide(letter) {
            units.extend(word.take().map(|start| (start, index)));
            units.push((index, end));
        } else {
            word.get_or_insert(index);
        }
    }
    units.extend(word.map(|start| (start, text.len())));
    units
}

fn is_wide(letter: char) -> bool {
    matches!(letter, '\u{2E80}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}'
        | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}')
}

/// The unit under a point, or the nearest one on the nearest line.
pub fn nearest(lines: &[TextLine], point: Point) -> Option<Place> {
    let vertical = |rect: &Rect| (rect.y - point.y).max(point.y - rect.bottom()).max(0.);
    let horizontal = |rect: &Rect| (rect.x - point.x).max(point.x - rect.right()).max(0.);
    let far = |rect: &Rect| (vertical(rect), horizontal(rect));
    let (line, found) = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.units.is_empty())
        .min_by(|(_, a), (_, b)| far(&a.rect).partial_cmp(&far(&b.rect)).unwrap())?;
    let (unit, _) = found
        .units
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| horizontal(&a.rect).total_cmp(&horizontal(&b.rect)))?;
    Some(Place { line, unit })
}

/// The text from one unit to another, in whichever order they are given.
pub fn text_between(lines: &[TextLine], a: Place, b: Place) -> String {
    let (from, to) = (a.min(b), a.max(b));
    let mut parts = Vec::new();
    for (index, line) in lines.iter().enumerate().take(to.line + 1).skip(from.line) {
        let start = if index == from.line {
            line.units[from.unit].start
        } else {
            0
        };
        let end = if index == to.line {
            line.units[to.unit].end
        } else {
            line.text.len()
        };
        parts.push(&line.text[start..end]);
    }
    parts.join("\n")
}

/// The rectangles to highlight for a selection, one for each line.
pub fn rects_between(lines: &[TextLine], a: Place, b: Place) -> Vec<Rect> {
    let (from, to) = (a.min(b), a.max(b));
    (from.line..=to.line)
        .filter_map(|index| {
            let units = &lines[index].units;
            let first = if index == from.line { from.unit } else { 0 };
            let last = if index == to.line {
                to.unit
            } else {
                units.len().checked_sub(1)?
            };
            around(units.get(first..=last)?)
        })
        .collect()
}

pub fn full_text(lines: &[TextLine]) -> String {
    lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text inside an area, for when more than the area was read.
pub fn within(lines: &[TextLine], area: &Rect) -> Vec<TextLine> {
    let inside = |rect: &Rect| area.contains(center(rect));
    lines
        .iter()
        .filter_map(|line| {
            if line.units.is_empty() {
                return inside(&line.rect).then(|| line.clone());
            }
            let first = line.units.iter().position(|unit| inside(&unit.rect))?;
            let last = line.units.iter().rposition(|unit| inside(&unit.rect))?;
            piece(line, first, last)
        })
        .collect()
}

/// The largest picture that is read as one. In wider ones the system finds little of small text and,
/// from about 2050 pixels, often none, without an error.
const TILE: (f32, f32) = (1950., 1300.);
/// How far tiles reach over their neighbors, so that words and lines at their edges are whole.
const OVERLAP: (f32, f32) = (320., 80.);

/// Cuts a picture into tiles to read. Each comes as the area to read and the part of it whose
/// text counts, which no other tile has.
pub fn tiles(width: f32, height: f32) -> Vec<(Rect, Rect)> {
    let columns = parts(width, OVERLAP.0, TILE.0);
    let rows = parts(height, OVERLAP.1, TILE.1);
    let whole = Rect::new(0., 0., width, height);
    let (step_x, step_y) = ((width / columns).ceil(), (height / rows).ceil());
    let mut tiles = Vec::new();
    for row in 0..rows as u32 {
        for column in 0..columns as u32 {
            let core = Rect::new(column as f32 * step_x, row as f32 * step_y, step_x, step_y);
            let area = Rect::new(
                core.x - OVERLAP.0,
                core.y - OVERLAP.1,
                core.width + OVERLAP.0 * 2.,
                core.height + OVERLAP.1 * 2.,
            );
            tiles.push((area.intersect(&whole), core));
        }
    }
    tiles
}

/// How many parts a length needs for each to be short enough with what it shares.
fn parts(length: f32, overlap: f32, longest: f32) -> f32 {
    let mut count = 1.;
    while length / count + overlap * f32::min(count - 1., 2.) > longest {
        count += 1.;
    }
    count
}

/// Puts the text of tiles together, given from left to right and from top to bottom, each with the
/// part of it that counts.
///
/// Two tiles place the same character a little differently, so what lies on a seam could be in
/// both parts or in neither. A line therefore goes on after the last piece the tile on its left
/// has given, and a line both of two tiles above each other have is taken once.
pub fn join(tiles: Vec<(Rect, Vec<TextLine>)>) -> Vec<TextLine> {
    /// How far lines may lie on the other side of a seam between rows.
    const SLACK: f32 = 12.;
    if tiles.len() == 1 {
        return tiles.into_iter().flat_map(|(_, lines)| lines).collect();
    }
    let mut lines: Vec<TextLine> = Vec::new();
    for (core, found) in tiles {
        for line in found {
            let middle = line.rect.y + line.rect.height / 2.;
            if middle < core.y - SLACK || middle >= core.bottom() + SLACK {
                continue;
            }
            let left = (core.x > 0.)
                .then(|| lines.iter().position(|left| goes_on(left, &line, core.x)))
                .flatten();
            let start = match left {
                Some(left) => {
                    let end = lines[left].rect.right();
                    line.units
                        .iter()
                        .position(|unit| center(&unit.rect).x > end)
                }
                None => line
                    .units
                    .iter()
                    .position(|unit| unit.rect.right() > core.x),
            };
            let last = line
                .units
                .iter()
                .rposition(|unit| center(&unit.rect).x < core.right());
            let (Some(first), Some(last)) = (start, last) else {
                continue;
            };
            let Some(piece) = piece(&line, first, last) else {
                continue;
            };
            match left {
                Some(left) => append(&mut lines[left], piece),
                None if lines.iter().any(|other| is_same(other, &piece)) => {}
                None => lines.push(piece),
            }
        }
    }
    in_reading_order(lines)
}

fn center(rect: &Rect) -> Point {
    Point::new(rect.x + rect.width / 2., rect.y + rect.height / 2.)
}

/// Whether `line` is the rest of `left`, which ends at the seam at `x`.
fn goes_on(left: &TextLine, line: &TextLine, x: f32) -> bool {
    let end = left.rect.right();
    let height = left.rect.height.min(line.rect.height);
    let shared = left.rect.bottom().min(line.rect.bottom()) - left.rect.y.max(line.rect.y);
    let next = line.units.iter().find(|unit| center(&unit.rect).x > end);
    (end - x).abs() < OVERLAP.0
        && shared > height * 0.6
        && next.is_some_and(|next| (next.rect.x - end).abs() < height * 1.2)
}

fn is_same(a: &TextLine, b: &TextLine) -> bool {
    let shared = a.rect.intersect(&b.rect);
    let size = |rect: &Rect| rect.width * rect.height;
    size(&shared) > size(&a.rect).min(size(&b.rect)) * 0.5
}

/// The units of a line from `first` to `last` as a line of their own.
fn piece(line: &TextLine, first: usize, last: usize) -> Option<TextLine> {
    let units = line.units.get(first..=last)?;
    let (start, end) = (units.first()?.start, units.last()?.end);
    Some(TextLine {
        text: line.text[start..end].into(),
        rect: around(units)?,
        units: units
            .iter()
            .map(|unit| Unit {
                start: unit.start - start,
                end: unit.end - start,
                rect: unit.rect,
            })
            .collect(),
    })
}

fn append(left: &mut TextLine, right: TextLine) {
    let gap = right.rect.x - left.rect.right();
    let is_word = |letter: Option<char>| letter.is_some_and(|letter| !is_wide(letter));
    // Pieces without wide letters are words, however close they stand.
    let are_words = is_word(left.text.chars().last()) && is_word(right.text.chars().next());
    if are_words || gap > left.rect.height * 0.3 {
        left.text.push(' ');
    }
    let start = left.text.len();
    left.text.push_str(&right.text);
    left.units.extend(right.units.into_iter().map(|unit| Unit {
        start: unit.start + start,
        end: unit.end + start,
        rect: unit.rect,
    }));
    if let Some(rect) = around(&left.units) {
        left.rect = rect;
    }
}

/// From top to bottom, and from left to right among lines at one height.
fn in_reading_order(mut lines: Vec<TextLine>) -> Vec<TextLine> {
    let middle = |line: &TextLine| line.rect.y + line.rect.height / 2.;
    lines.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
    let mut start = 0;
    while start < lines.len() {
        let limit = middle(&lines[start]) + lines[start].rect.height / 2.;
        let count = lines[start..]
            .partition_point(|line| middle(line) < limit)
            .max(1);
        lines[start..start + count].sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
        start += count;
    }
    lines
}

/// The places of the words of a search, whatever their case.
pub fn find(lines: &[TextLine], query: &str) -> Vec<Rect> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut rects = Vec::new();
    for line in lines {
        // Lower case can be longer or shorter, so places are kept only where it is not.
        let lower = line.text.to_lowercase();
        if lower.len() != line.text.len() {
            continue;
        }
        for word in &words {
            for (start, found) in lower.match_indices(word.as_str()) {
                let end = start + found.len();
                let units: Vec<Unit> = line
                    .units
                    .iter()
                    .filter(|unit| unit.start < end && unit.end > start)
                    .cloned()
                    .collect();
                rects.extend(around(&units));
            }
        }
    }
    rects
}

/// The places of phone numbers, keys and the like.
pub fn sensitive_rects(lines: &[TextLine]) -> Vec<Rect> {
    let mut rects = Vec::new();
    for line in lines {
        for (_, range) in sensitive::find(&line.text) {
            let units: Vec<Unit> = line
                .units
                .iter()
                .filter(|unit| unit.start < range.end && unit.end > range.start)
                .cloned()
                .collect();
            rects.extend(around(&units));
        }
    }
    rects
}

fn around(units: &[Unit]) -> Option<Rect> {
    let (first, rest) = units.split_first()?;
    Some(rest.iter().fold(first.rect, |all, unit| {
        Rect::from_corners(
            Point::new(all.x.min(unit.rect.x), all.y.min(unit.rect.y)),
            Point::new(
                all.right().max(unit.rect.right()),
                all.bottom().max(unit.rect.bottom()),
            ),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_finds_words_in_any_case() {
        let lines = [line("Total price 12", 0.), line("总价 price", 40.)];
        assert_eq!(find(&lines, "PRICE").len(), 2);
        assert_eq!(find(&lines, "总 12").len(), 2);
        assert_eq!(find(&lines, "总价"), [Rect::new(0., 40., 60., 20.)]);
        assert!(find(&lines, "").is_empty());
    }

    #[test]
    fn words_that_were_read_in_two_parts_stay_apart() {
        let after = |mut line: TextLine, x: f32| {
            for unit in &mut line.units {
                unit.rect.x += x;
            }
            line.rect.x += x;
            line
        };
        let mut words = line("in your", 0.);
        append(&mut words, after(line("workspace", 0.), 72.));
        assert_eq!(words.text, "in your workspace");
        assert_eq!(words.units.len(), 3);
        assert_eq!(words.rect.right(), 162.);
        let mut wide = line("识别", 0.);
        let end = wide.rect.right();
        append(&mut wide, after(line("文字", 0.), end + 2.));
        assert_eq!(wide.text, "识别文字");
        append(&mut wide, after(line("翻译", 0.), end * 2. + 20.));
        assert_eq!(wide.text, "识别文字 翻译");
    }

    /// A line whose bytes are ten pixels wide each.
    fn line(text: &str, y: f32) -> TextLine {
        let place = |start: usize, end: usize| {
            Rect::new(start as f32 * 10., y, (end - start) as f32 * 10., 20.)
        };
        let units = split_units(text)
            .into_iter()
            .map(|(start, end)| Unit {
                start,
                end,
                rect: place(start, end),
            })
            .collect();
        TextLine {
            text: text.into(),
            rect: place(0, text.len()),
            units,
        }
    }

    #[test]
    fn only_the_text_inside_an_area_is_kept() {
        let lines = [line("Total price 12", 0.), line("Below", 40.)];
        let kept = within(&lines, &Rect::new(55., 0., 60., 30.));
        assert_eq!(full_text(&kept), "price");
        let unit = &kept[0].units[0];
        assert_eq!((unit.start, unit.end), (0, 5));
        assert_eq!(unit.rect, Rect::new(60., 0., 50., 20.));
        assert_eq!(within(&lines, &Rect::new(0., 0., 200., 80.)), lines);
    }

    #[test]
    fn small_pictures_are_read_as_one() {
        let whole = Rect::new(0., 0., 1200., 800.);
        assert_eq!(tiles(1200., 800.), [(whole, whole)]);
    }

    #[test]
    fn tiles_cover_a_display_once() {
        let tiles = tiles(3472., 2266.);
        assert_eq!(tiles.len(), 6);
        assert!(
            tiles
                .iter()
                .all(|(area, _)| area.width <= 1950. && area.height <= 1300.)
        );
        let whole = Rect::new(0., 0., 3472., 2266.);
        let counted = tiles.iter().map(|(_, core)| core.intersect(&whole));
        assert_eq!(
            counted.map(|core| core.width * core.height).sum::<f32>(),
            3472. * 2266.
        );
        let (area, core) = &tiles[5];
        assert_eq!((area.x, area.right()), (core.x - 320., 3472.));
    }

    #[test]
    fn lines_across_tiles_are_one_again() {
        // Both tiles saw the words at the edge, which is at 110.
        let left = line("Total price", 0.);
        let mut right = line("price 12", 2.);
        for unit in &mut right.units {
            unit.rect.x += 60.;
        }
        let below = line("下一行", 40.);
        let halves = |x| Rect::new(x, 0., 85., 100.);
        let joined = join(vec![
            (halves(0.), vec![left, below.clone()]),
            (halves(85.), vec![right]),
        ]);
        assert_eq!(full_text(&joined), "Total price 12\n下一行");
        let line = &joined[0];
        let words: Vec<&str> = line
            .units
            .iter()
            .map(|it| &line.text[it.start..it.end])
            .collect();
        assert_eq!(words, ["Total", "price", "12"]);
        assert_eq!(joined[1], below);
    }

    #[test]
    fn characters_on_a_seam_come_once() {
        // Each character is 30 wide, so the seam at 45 is in the middle of the second one.
        for shift in [-3., 0., 3.] {
            let left = line("检查设置", 10.);
            let mut right = left.clone();
            for unit in &mut right.units {
                unit.rect.x += shift;
            }
            let tile = |x, y| Rect::new(x, y, 45., 20.);
            let joined = join(vec![
                (tile(0., 0.), vec![left.clone()]),
                (tile(45., 0.), vec![right.clone()]),
                // The tiles below reach far enough up to see the line, too.
                (tile(0., 20.), vec![left]),
                (tile(45., 20.), vec![]),
            ]);
            // The third character lies beyond the parts that count.
            assert_eq!(
                full_text(&joined).chars().take(2).collect::<String>(),
                "检查"
            );
            assert_eq!(joined.len(), 1, "{shift}: {joined:?}");
        }
    }

    #[test]
    fn words_stay_whole_and_characters_stand_alone() {
        let text = "打开 Snipeek v1.0 吧";
        let units: Vec<&str> = split_units(text)
            .into_iter()
            .map(|(start, end)| &text[start..end])
            .collect();
        assert_eq!(units, ["打", "开", "Snipeek", "v1.0", "吧"]);
    }

    #[test]
    fn a_selection_reads_the_same_in_both_directions() {
        let lines = [line("first line here", 0.), line("second one", 30.)];
        let from = nearest(&lines, Point::new(75., 10.)).unwrap();
        let to = nearest(&lines, Point::new(20., 100.)).unwrap();
        assert_eq!(text_between(&lines, from, to), "line here\nsecond");
        assert_eq!(text_between(&lines, to, from), "line here\nsecond");
        assert_eq!(rects_between(&lines, from, to).len(), 2);
        assert_eq!(
            rects_between(&lines, from, to)[0],
            Rect::new(60., 0., 90., 20.)
        );
    }

    #[test]
    fn only_the_private_part_of_a_line_is_covered() {
        let lines = [line("call 13800138000 now", 0.), line("nothing", 30.)];
        assert_eq!(sensitive_rects(&lines), [Rect::new(50., 0., 110., 20.)]);
    }
}

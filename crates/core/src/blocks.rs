//! Recognized lines that belong together: which of them make up a paragraph, and in which order a
//! page with columns is read.

use std::ops::Range;

use crate::Rect;
use crate::annotation::union;
use crate::ocr::{Place, TextLine};
use crate::text::{self, Font};

/// Recognized text in the order in which it is read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub lines: Vec<TextLine>,
    /// Which lines make up each paragraph. A label or a heading is one as well.
    pub blocks: Vec<Range<usize>>,
}

impl Page {
    pub fn new(lines: Vec<TextLine>) -> Self {
        let sizes: Vec<f32> = lines.iter().map(size_of).collect();
        let blocks = paragraphs(&lines, &sizes);
        let areas: Vec<Rect> = blocks.iter().map(|block| around(&lines, block)).collect();
        let is_prose: Vec<bool> = blocks.iter().map(|block| block.len() > 1).collect();
        let mut order = Vec::new();
        let all: Vec<usize> = (0..blocks.len()).collect();
        put_in_order(&all, &areas, &is_prose, &mut order);
        let mut lines: Vec<Option<TextLine>> = lines.into_iter().map(Some).collect();
        let mut page = Self::default();
        for block in order {
            let start = page.lines.len();
            let own = blocks[block].iter().filter_map(|line| lines[*line].take());
            page.lines.extend(own);
            page.blocks.push(start..page.lines.len());
        }
        page
    }

    pub fn block_of(&self, line: usize) -> Option<usize> {
        self.blocks.iter().position(|block| block.contains(&line))
    }

    pub fn block_area(&self, block: usize) -> Rect {
        let lines: Vec<usize> = self.blocks[block].clone().collect();
        around(&self.lines, &lines)
    }

    /// The text of one paragraph without the breaks between its lines.
    pub fn block_text(&self, block: usize) -> String {
        let lines = self.blocks[block].clone();
        flow(self.lines[lines].iter().map(|line| line.text.as_str()))
    }

    /// The text of a paragraph without the dot before an item of a list.
    pub fn body(&self, block: usize) -> String {
        let text = self.block_text(block);
        without_dot(&text).to_owned()
    }

    /// Everything from the first to the last piece.
    pub fn all(&self) -> Option<(Place, Place)> {
        let has_units = |(_, line): &(usize, &TextLine)| !line.units.is_empty();
        let (first, _) = self.lines.iter().enumerate().find(has_units)?;
        let (last, line) = self.lines.iter().enumerate().rfind(has_units)?;
        let from = Place {
            line: first,
            unit: 0,
        };
        let to = Place {
            line: last,
            unit: line.units.len() - 1,
        };
        Some((from, to))
    }

    /// Whether a line stands to the right of another like the next cell of a table.
    fn is_beside(&self, left: usize, right: usize) -> bool {
        let is_alone = |line| {
            let block = self.block_of(line).map(|block| self.blocks[block].len());
            block == Some(1)
        };
        let (a, b) = (&self.lines[left].rect, &self.lines[right].rect);
        let is_level = (middle(a) - middle(b)).abs() < a.height.min(b.height) * 0.5;
        is_level && b.x >= a.right() && is_alone(left) && is_alone(right)
    }

    /// The text from one piece to another, in whichever order they are given. Lines of a paragraph
    /// are put together unless they are to be kept as they are. What stands beside each other is
    /// parted by tabs, so that a table can be pasted as one.
    pub fn text(&self, a: Place, b: Place, keeps_lines: bool) -> String {
        let (from, to) = (a.min(b), a.max(b));
        let mut text = String::new();
        let mut before: Option<(usize, &str)> = None;
        for index in from.line..=to.line {
            let line = &self.lines[index];
            let start = match index == from.line {
                true => line.units[from.unit].start,
                false => 0,
            };
            let end = match index == to.line {
                true => line.units[to.unit].end,
                false => line.text.len(),
            };
            let part = &line.text[start..end];
            let block = self.block_of(index).unwrap_or(usize::MAX);
            match before {
                Some((last, above)) if last == block && !keeps_lines => {
                    append(&mut text, above, part);
                }
                Some(_) => {
                    let is_beside = self.is_beside(index - 1, index);
                    text.push(if is_beside { '\t' } else { '\n' });
                    text.push_str(part);
                }
                None => text.push_str(part),
            }
            before = Some((block, part));
        }
        text
    }

    /// The word around a piece. Chinese has no spaces, so there it reaches to the next mark.
    pub fn word(&self, at: Place) -> (Place, Place) {
        let line = &self.lines[at.line];
        let kind = |unit: usize| {
            let unit = &line.units[unit];
            let text = &line.text[unit.start..unit.end];
            text.chars().next().map_or(Kind::Mark, kind_of)
        };
        let own = kind(at.unit);
        if own != Kind::Wide {
            return (at, at);
        }
        let mut from = at.unit;
        while from > 0 && kind(from - 1) == own {
            from -= 1;
        }
        let mut to = at.unit;
        while to + 1 < line.units.len() && kind(to + 1) == own {
            to += 1;
        }
        (Place { unit: from, ..at }, Place { unit: to, ..at })
    }

    /// The whole paragraph around a piece.
    pub fn paragraph(&self, at: Place) -> (Place, Place) {
        let lines = self
            .block_of(at.line)
            .map_or(at.line..at.line + 1, |block| self.blocks[block].clone());
        let written = |line: &usize| !self.lines[*line].units.is_empty();
        let first = lines.clone().find(written).unwrap_or(at.line);
        let last = lines.rev().find(written).unwrap_or(at.line);
        let from = Place {
            line: first,
            unit: 0,
        };
        let to = Place {
            line: last,
            unit: self.lines[last].units.len().saturating_sub(1),
        };
        (from, to)
    }
}

/// How large the letters of a line are. The height of a line depends on which letters are in it, and
/// its width does not.
pub fn size_of(line: &TextLine) -> f32 {
    const TRIED: f32 = 100.;
    let (width, _) = text::measure(&line.text, TRIED, Font::default());
    let tall = line.rect.height;
    match width > 0. {
        true => (TRIED * line.rect.width / width).clamp(tall * 0.75, tall * 1.35),
        false => tall,
    }
}

/// Puts the lines of a paragraph together.
pub fn flow<'a>(lines: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = String::new();
    let mut above = "";
    for (index, line) in lines.into_iter().enumerate() {
        match index {
            0 => text.push_str(line),
            _ => append(&mut text, above, line),
        }
        above = line;
    }
    text
}

fn append(text: &mut String, above: &str, line: &str) {
    let mut end = above.trim_end().chars().rev();
    let (last, one_before) = (end.next(), end.next());
    let first = line.trim_start().chars().next();
    let is_cut = last == Some('-')
        && one_before.is_some_and(char::is_alphabetic)
        && first.is_some_and(char::is_lowercase);
    text.truncate(text.trim_end().len());
    if is_cut {
        // A word that was cut in two at the end of the line.
        text.pop();
    } else if !(last.is_some_and(has_no_spaces) || first.is_some_and(has_no_spaces)) {
        text.push(' ');
    }
    text.push_str(line.trim_start());
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Letter,
    Wide,
    Mark,
}

fn kind_of(letter: char) -> Kind {
    match letter {
        _ if !letter.is_alphanumeric() => Kind::Mark,
        _ if has_no_spaces(letter) => Kind::Wide,
        _ => Kind::Letter,
    }
}

/// Whether a letter belongs to a script that has no spaces between words. Korean has them.
fn has_no_spaces(letter: char) -> bool {
    matches!(letter, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}'
        | '\u{20000}'..='\u{3FFFF}')
}

/// A text without the spaces that Chinese and Japanese do not have around their marks.
pub fn tidy(text: &str) -> String {
    let is_mark = |letter: Option<char>| {
        letter.is_some_and(
            |letter| matches!(letter, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FF65}'),
        )
    };
    let mut tidied = String::new();
    for word in text.split_whitespace() {
        let is_apart =
            !tidied.is_empty() && !is_mark(tidied.chars().last()) && !is_mark(word.chars().next());
        if is_apart {
            tidied.push(' ');
        }
        tidied.push_str(word);
    }
    tidied
}

/// Whether a text says anything in a language. Numbers and addresses are the same in all of them.
pub fn is_language(text: &str) -> bool {
    let text = text.trim();
    let is_address = !text.contains(char::is_whitespace)
        && (text.contains("://")
            || text.starts_with("www.")
            || text.starts_with(['/', '~', '@', '#'])
            || (text.contains('@') && text.contains('.')));
    let wide = text.chars().any(|letter| kind_of(letter) == Kind::Wide);
    let letters = text.chars().filter(|letter| letter.is_alphabetic()).count();
    !is_address && (wide || letters >= 2)
}

fn around(lines: &[TextLine], block: &[usize]) -> Rect {
    let areas = block.iter().map(|line| lines[*line].rect);
    areas
        .reduce(|all, area| union(&all, &area))
        .unwrap_or_default()
}

fn middle(rect: &Rect) -> f32 {
    rect.y + rect.height / 2.
}

/// Finds the lines that carry on from one another.
fn paragraphs(lines: &[TextLine], sizes: &[f32]) -> Vec<Vec<usize>> {
    // The nearest line under each that stands like it, if that has no nearer one over it.
    let follows = |above: usize, below: usize| {
        let (a, b) = (&lines[above].rect, &lines[below].rect);
        let (small, large) = (
            sizes[above].min(sizes[below]),
            sizes[above].max(sizes[below]),
        );
        let pitch = middle(b) - middle(a);
        let shared = a.right().min(b.right()) - a.x.max(b.x);
        let centers = (a.x + a.width / 2. - b.x - b.width / 2.).abs();
        // The first line of a paragraph may stand a little further in.
        let is_aligned =
            (-0.8 * small..3.2 * small).contains(&(a.x - b.x)) || centers < 0.6 * small;
        let is_near = pitch > small * 0.8 && pitch < small * 2.2;
        (large < small * 1.22 && is_near && shared > a.width.min(b.width) * 0.5 && is_aligned)
            .then_some(pitch)
    };
    let nearest = |found: &mut dyn Iterator<Item = (usize, f32)>| {
        found
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(line, _)| line)
    };
    let count = lines.len();
    let under: Vec<Option<usize>> = (0..count)
        .map(|above| nearest(&mut (0..count).filter_map(|b| Some((b, follows(above, b)?)))))
        .collect();
    let over: Vec<Option<usize>> = (0..count)
        .map(|below| nearest(&mut (0..count).filter_map(|a| Some((a, follows(a, below)?)))))
        .collect();
    let next = |line: usize| under[line].filter(|below| over[*below] == Some(line));
    let is_first = |line: usize| !over[line].is_some_and(|above| next(above) == Some(line));
    let mut blocks = Vec::new();
    for first in (0..count).filter(|line| is_first(*line)) {
        let mut run = vec![first];
        while let Some(below) = next(run[run.len() - 1]) {
            run.push(below);
        }
        blocks.extend(cut(&run, lines, sizes));
    }
    blocks
}

/// Cuts lines that stand under each other where one does not carry on from the other: a line that
/// had room for the next word was ended on purpose.
fn cut(run: &[usize], lines: &[TextLine], sizes: &[f32]) -> Vec<Vec<usize>> {
    let right = run
        .iter()
        .map(|line| lines[*line].rect.right())
        .fold(f32::MIN, f32::max);
    let widest = run
        .iter()
        .map(|line| lines[*line].rect.width)
        .fold(0., f32::max);
    let pitch = |pair: &[usize]| middle(&lines[pair[1]].rect) - middle(&lines[pair[0]].rect);
    let tightest = run.windows(2).map(pitch).fold(f32::MAX, f32::min);
    let is_full = |pair: &[usize]| {
        let (above, below, size) = (&lines[pair[0]], &lines[pair[1]], sizes[pair[0]]);
        let word = below.units.first().map_or(0., |unit| unit.rect.width);
        let is_wide = below.text.chars().next().is_some_and(has_no_spaces);
        let needed = word + if is_wide { 0. } else { size * 0.25 };
        // Of lines around one middle, both ends say how full they are.
        let left_over = (right - above.rect.right()).min(widest - above.rect.width);
        left_over < needed + size * 0.35
    };
    let full = run.windows(2).filter(|pair| is_full(pair)).count();
    // The items of a menu stand like lines of a text, but the longest alone looks full.
    let is_list = run.len() > 2 && full * 2 < run.len() - 1;
    let mut blocks = vec![vec![run[0]]];
    for pair in run.windows(2) {
        let (above, below) = (&lines[pair[0]], &lines[pair[1]]);
        let carries_on = is_full(pair)
            && pitch(pair) < tightest * 1.25
            && !is_item(&below.text)
            && reads_on(above, below, is_list);
        match carries_on {
            true => blocks.last_mut().expect("there is one").push(pair[1]),
            false => blocks.push(vec![pair[1]]),
        }
    }
    blocks
}

/// Whether the words of two lines can be of one sentence or text.
fn reads_on(above: &TextLine, below: &TextLine, is_list: bool) -> bool {
    let Some(last) = above.text.trim_end().chars().last() else {
        return false;
    };
    let Some(first) = below.text.trim_start().chars().next() else {
        return false;
    };
    if first.is_lowercase() || matches!(last, '-' | ',' | '，' | '、' | '；' | '(' | '（') {
        return true;
    }
    if is_list {
        return false;
    }
    let count = above.units.len();
    let ends = matches!(
        last,
        '.' | '!' | '?' | ':' | ';' | '。' | '！' | '？' | '：'
    );
    match has_no_spaces(first) || has_no_spaces(last) {
        true => count >= 8,
        // A name or a new sentence can begin a line, but so do the labels of a list.
        false => count >= 7 || (ends && count >= 3),
    }
}

fn is_dot(letter: char) -> bool {
    matches!(
        letter,
        '•' | '·' | '◦' | '▪' | '●' | '○' | '■' | '□' | '✓' | '*' | '–' | '—'
    )
}

/// What an item of a list says, without the dot before it.
pub fn without_dot(text: &str) -> &str {
    let rest = text.trim_start_matches(is_dot).trim_start();
    let rest = rest.strip_prefix("- ").unwrap_or(rest);
    if rest.is_empty() { text } else { rest }
}

/// Whether a line begins like an item of a list.
fn is_item(text: &str) -> bool {
    let text = text.trim_start();
    if text.starts_with(is_dot)
        || text.starts_with("- ")
        || text.starts_with(|c| matches!(c, '①'..='⑳'))
    {
        return true;
    }
    let inner = text.trim_start_matches(['(', '（']);
    let digits = inner.chars().take_while(char::is_ascii_digit).count();
    let mut rest = inner[digits..].chars();
    let is_marked = matches!(rest.next(), Some('.' | ')' | '、' | '）' | '．'));
    // Not a number with a point in it.
    (1..=3).contains(&digits) && is_marked && !rest.next().is_some_and(|c| c.is_ascii_digit())
}

/// Orders the parts of a page. Columns of text are read one after the other, and everything else
/// from top to bottom and from left to right.
fn put_in_order(some: &[usize], areas: &[Rect], is_prose: &[bool], order: &mut Vec<usize>) {
    if some.len() < 2 {
        order.extend(some);
        return;
    }
    if let Some((left, right)) = columns(some, areas, is_prose) {
        put_in_order(&left, areas, is_prose, order);
        put_in_order(&right, areas, is_prose, order);
        return;
    }
    let rows = rows(some, areas);
    if rows.len() < 2 {
        let mut row = some.to_vec();
        row.sort_by(|a, b| areas[*a].x.total_cmp(&areas[*b].x));
        order.extend(row);
        return;
    }
    let mut from = 0;
    while from < rows.len() {
        // As many rows as have the same columns.
        let split = (from + 1..=rows.len()).rev().find_map(|to| {
            let part = rows[from..to].concat();
            columns(&part, areas, is_prose).map(|_| (to, part))
        });
        match split {
            Some((to, part)) => {
                put_in_order(&part, areas, is_prose, order);
                from = to;
            }
            None => {
                let mut row = rows[from].clone();
                // What stands beside each other goes from left to right, even if one begins higher.
                row.sort_by(|a, b| areas[*a].x.total_cmp(&areas[*b].x));
                order.extend(row);
                from += 1;
            }
        }
    }
}

/// Parts with nothing beside them that reaches into both, from top to bottom.
fn rows(some: &[usize], areas: &[Rect]) -> Vec<Vec<usize>> {
    let mut sorted = some.to_vec();
    sorted.sort_by(|a, b| middle(&areas[*a]).total_cmp(&middle(&areas[*b])));
    let mut rows: Vec<(f32, Vec<usize>)> = Vec::new();
    sorted.sort_by(|a, b| areas[*a].y.total_cmp(&areas[*b].y));
    for part in sorted {
        let area = &areas[part];
        // Boxes of lines that are close reach a little into each other.
        let slack = area.height.min(24.) * 0.3;
        match rows.last_mut() {
            Some((bottom, row)) if area.y + slack < *bottom => {
                *bottom = bottom.max(area.bottom());
                row.push(part);
            }
            _ => rows.push((area.bottom(), vec![part])),
        }
    }
    rows.into_iter().map(|(_, row)| row).collect()
}

/// Cuts parts in two where nothing crosses from top to bottom, if there is running text in them. A
/// table looks the same but is read by its rows.
fn columns(some: &[usize], areas: &[Rect], is_prose: &[bool]) -> Option<(Vec<usize>, Vec<usize>)> {
    let mut sorted = some.to_vec();
    sorted.sort_by(|a, b| areas[*a].x.total_cmp(&areas[*b].x));
    let mut right = f32::MIN;
    let mut best: Option<(f32, usize)> = None;
    for (index, part) in sorted.iter().enumerate() {
        let gap = areas[*part].x - right;
        if index > 0 && gap > 12. && best.is_none_or(|(widest, _)| gap > widest) {
            best = Some((gap, index));
        }
        right = right.max(areas[*part].right());
    }
    let (_, index) = best?;
    let (left, right) = sorted.split_at(index);
    let has_text = |side: &[usize]| side.iter().any(|part| is_prose[*part]);
    (has_text(left) || has_text(right)).then(|| (left.to_vec(), right.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::{Unit, split_units};

    /// A line as it would be found, with letters of a size.
    fn line(x: f32, y: f32, size: f32, text: &str) -> TextLine {
        let width = |text: &str| text::measure(text, size, Font::default()).0;
        let units = split_units(text).into_iter().map(|(start, end)| Unit {
            start,
            end,
            rect: Rect::new(x + width(&text[..start]), y, width(&text[start..end]), size),
        });
        TextLine {
            text: text.into(),
            rect: Rect::new(x, y, width(text), size),
            units: units.collect(),
        }
    }

    fn texts(lines: Vec<TextLine>) -> Vec<String> {
        let page = Page::new(lines);
        (0..page.blocks.len())
            .map(|block| page.block_text(block))
            .collect()
    }

    #[test]
    fn lines_of_a_paragraph_are_put_together() {
        let found = texts(vec![
            line(20., 20., 32., "Release notes"),
            line(
                20.,
                80.,
                16.,
                "This version reads text in columns and keeps para-",
            ),
            line(
                20.,
                104.,
                16.,
                "graphs together, so that what is copied has no line",
            ),
            line(20., 128., 16., "breaks in it."),
            line(20., 170., 16., "Another paragraph begins here."),
        ]);
        assert_eq!(
            found,
            [
                "Release notes",
                "This version reads text in columns and keeps paragraphs together, so that what is copied has no line breaks in it.",
                "Another paragraph begins here.",
            ]
        );
        let found = texts(vec![
            line(52., 20., 16., "截图之后可以直接选取图中的文字，"),
            line(20., 46., 16., "复制时会自动合并同一段里的换行，不用"),
            line(20., 72., 16., "再手动整理。"),
        ]);
        let whole =
            "截图之后可以直接选取图中的文字，复制时会自动合并同一段里的换行，不用再手动整理。";
        assert_eq!(found, [whole]);
    }

    #[test]
    fn menus_and_lists_stay_apart() {
        let items = [
            "New Window",
            "Open Recent Projects in a Folder",
            "Close",
            "Print",
        ];
        let place = |(index, text): (usize, &&str)| line(20., 20. + index as f32 * 26., 14., text);
        assert_eq!(texts(items.iter().enumerate().map(place).collect()), items);
        let items = ["新建窗口", "在访达中显示所有隐藏的文件", "关闭", "打印"];
        assert_eq!(texts(items.iter().enumerate().map(place).collect()), items);
        let items = [
            "1. Take a capture of the screen",
            "2. Choose what to do with it now",
            "3. Paste it anywhere you like it",
        ];
        assert_eq!(texts(items.iter().enumerate().map(place).collect()), items);
    }

    #[test]
    fn columns_are_read_one_after_the_other_and_tables_by_row() {
        let left = [
            "The first column has a text that",
            "goes on over a few lines and",
            "ends here.",
        ];
        let right = [
            "The second one stands beside it",
            "and is read after the first is",
            "done.",
        ];
        let mut lines = vec![line(20., 10., 30., "A page with two columns of text on it")];
        for row in 0..3 {
            let y = 80. + row as f32 * 24.;
            lines.push(line(20., y, 16., left[row]));
            lines.push(line(420., y, 16., right[row]));
        }
        let found = texts(lines);
        assert_eq!(found[1], left.join(" "));
        assert_eq!(found[2], right.join(" "));

        let mut lines = Vec::new();
        for (row, (name, value)) in [("Name", "Snipeek"), ("Size", "16 MB"), ("Kind", "App")]
            .into_iter()
            .enumerate()
        {
            let y = 20. + row as f32 * 30.;
            lines.push(line(300., y, 14., value));
            lines.push(line(20., y, 14., name));
        }
        let page = Page::new(lines);
        let (from, to) = page.all().unwrap();
        let rows = "Name\tSnipeek\nSize\t16 MB\nKind\tApp";
        assert_eq!(page.text(from, to, false), rows);
        assert_eq!(page.text(from, to, true), rows);
    }

    #[test]
    fn a_choice_is_copied_with_or_without_the_breaks() {
        let page = Page::new(vec![
            line(20., 20., 16., "Words that run on over the end of"),
            line(20., 44., 16., "a line."),
            line(20., 100., 16., "打开设置，再选择语言"),
        ]);
        let (from, to) = page.all().unwrap();
        let whole = "Words that run on over the end of a line.\n打开设置，再选择语言";
        assert_eq!(page.text(from, to, false), whole);
        assert_eq!(page.text(to, from, true).lines().count(), 3);
        let at = |line, unit| Place { line, unit };
        assert_eq!(page.text(at(0, 7), at(1, 0), false), "of a");
        // A double click takes a word, and in Chinese what stands between two marks.
        assert_eq!(page.word(at(0, 2)), (at(0, 2), at(0, 2)));
        assert_eq!(page.word(at(2, 1)), (at(2, 0), at(2, 3)));
        assert_eq!(page.paragraph(at(1, 0)), (at(0, 0), at(1, 1)));
    }

    #[test]
    fn the_mark_of_an_item_is_not_part_of_what_it_says() {
        let page = Page::new(vec![
            line(20., 20., 16., "• Mute a conversation"),
            line(20., 60., 16., "- Follow a project"),
            line(20., 100., 16., "1. Open the menu"),
            line(20., 140., 16., "—"),
        ]);
        let said: Vec<String> = (0..4).map(|block| page.body(block)).collect();
        assert_eq!(
            said,
            [
                "Mute a conversation",
                "Follow a project",
                "1. Open the menu",
                "—"
            ]
        );
    }

    #[test]
    fn chinese_marks_have_no_spaces_around_them() {
        assert_eq!(
            tidy("我们每天发送。 您可以关闭。"),
            "我们每天发送。您可以关闭。"
        );
        assert_eq!(tidy(" One  text. Another. "), "One text. Another.");
    }

    #[test]
    fn only_words_have_a_language() {
        for text in ["Open", "打", "3 items", "Hello, world"] {
            assert!(is_language(text), "{text}");
        }
        for text in [
            "",
            "42%",
            "https://a.com/b",
            "me@example.com",
            "~/Code/a",
            "A",
            "12:30",
        ] {
            assert!(!is_language(text), "{text}");
        }
    }
}

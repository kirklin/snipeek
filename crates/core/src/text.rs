//! Text on images, shaped with the fonts of the system.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use cosmic_text::fontdb::{Database, FaceInfo, ID, Language};
use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family as Named, Font as Loaded, FontSystem, Metrics,
    Shaping, Stretch, Style, SwashCache, Weight,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tiny_skia::Pixmap;
use ttf_parser::{Face, Tag};

use crate::Rect;
use crate::annotation::{Color, union};

pub const LINE_HEIGHT: f32 = 1.3;

/// How thick letters are, where a family has a choice.
const WEIGHT: Weight = Weight::MEDIUM;

struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    /// What to write in for each family.
    cuts: HashMap<Font, Cut>,
}

/// The one of the fonts of a family that is nearest to how texts usually look.
#[derive(Clone, Copy)]
struct Cut {
    id: ID,
    weight: Weight,
    stretch: Stretch,
    style: Style,
}

static FONTS: LazyLock<(Mutex<Fonts>, Vec<Family>)> = LazyLock::new(|| {
    let mut system = FontSystem::new();
    let (families, cuts, ornaments) = find_families(system.db());
    // They go by the name and the weight of the letters, and would be taken for them.
    for id in ornaments {
        system.db_mut().remove_face(id);
    }
    let fonts = Fonts {
        system,
        cache: SwashCache::new(),
        cuts,
    };
    (Mutex::new(fonts), families)
});

/// What a text is written in: a family by its English name, or else the usual one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Font(Option<&'static str>);

impl Font {
    pub fn named(name: &str) -> Self {
        // There are only so many families, so their names can stay. That keeps a font as easy to
        // pass on as a color.
        static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
        let mut names = NAMES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let known = names.get(name).copied();
        let name = known.unwrap_or_else(|| {
            let name: &'static str = Box::leak(name.into());
            names.insert(name);
            name
        });
        Self(Some(name))
    }

    pub fn name(self) -> Option<&'static str> {
        self.0
    }

    pub fn is_usual(&self) -> bool {
        self.0.is_none()
    }
}

impl Serialize for Font {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Font {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = Option::<String>::deserialize(deserializer)?;
        Ok(name.map_or(Self::default(), |name| Self::named(&name)))
    }
}

/// A family of fonts on this computer.
#[derive(Clone, Debug)]
pub struct Family {
    pub font: Font,
    pub name: &'static str,
    /// What it is called in Chinese, if it says so.
    pub chinese_name: Option<String>,
    /// Whether simplified Chinese can be written in it.
    pub is_chinese: bool,
}

/// All families that letters can be written in, by name.
pub fn families() -> &'static [Family] {
    &FONTS.1
}

type Found = (Vec<Family>, HashMap<Font, Cut>, Vec<ID>);

/// The families with what to write in for each, and the fonts among them that hold no letters.
fn find_families(fonts: &Database) -> Found {
    let mut families: BTreeMap<&str, Vec<&FaceInfo>> = BTreeMap::new();
    for face in fonts.faces() {
        // Those with a dot are for the system alone, and its own font is the usual one.
        if let Some((name, _)) = face.families.first()
            && !name.starts_with('.')
            && name != "System Font"
        {
            families.entry(name).or_default().push(face);
        }
    }
    let (mut found, mut cuts, mut ornaments) = (Vec::new(), HashMap::new(), Vec::new());
    for (name, faces) in families {
        let mut others = Vec::new();
        let mut best: Option<((bool, u16, u16), Cut)> = None;
        let mut is_chinese = false;
        for face in &faces {
            let Some((chinese, weight)) = letters(fonts, face) else {
                others.push(face.id);
                continue;
            };
            is_chinese |= chinese;
            let far = (
                face.style != Style::Normal,
                face.stretch
                    .to_number()
                    .abs_diff(Stretch::Normal.to_number()),
                weight.0.abs_diff(WEIGHT.0),
            );
            let cut = Cut {
                id: face.id,
                weight,
                stretch: face.stretch,
                style: face.style,
            };
            if best.as_ref().is_none_or(|(least, _)| far < *least) {
                best = Some((far, cut));
            }
        }
        let Some((_, cut)) = best else {
            continue;
        };
        ornaments.extend(others);
        let font = Font::named(name);
        cuts.insert(font, cut);
        found.push(Family {
            font,
            name: font.name().unwrap_or_default(),
            chinese_name: faces.iter().find_map(|face| chinese_name(&face.families)),
            is_chinese,
        });
    }
    (found, cuts, ornaments)
}

/// Whether a font with letters has Chinese ones as well, and how thick they will be.
fn letters(fonts: &Database, info: &FaceInfo) -> Option<(bool, Weight)> {
    let look = |data: &[u8], index: u32| {
        let face = Face::parse(data, index).ok()?;
        face.glyph_index('a')?;
        let bends = face.variation_axes().into_iter().any(|axis| {
            let weights = axis.min_value..=axis.max_value;
            axis.tag == Tag::from_bytes(b"wght") && weights.contains(&f32::from(WEIGHT.0))
        });
        let weight = if bends { WEIGHT } else { info.weight };
        Some((face.glyph_index('这').is_some(), weight))
    };
    fonts.with_face_data(info.id, look).flatten()
}

fn chinese_name(names: &[(String, Language)]) -> Option<String> {
    let in_language = |wanted: Language| {
        let name = names.iter().find(|(_, language)| *language == wanted);
        name.map(|(name, _)| name.clone())
    };
    in_language(Language::Chinese_PeoplesRepublicOfChina)
        .or_else(|| in_language(Language::Chinese_Taiwan))
}

/// Reads the fonts of the system, which takes a moment. Call early, off the main thread.
pub fn warm_up() {
    measure("永a", 16., Font::default());
}

/// The width and height of a text, in pixels.
pub fn measure(text: &str, size: f32, font: Font) -> (f32, f32) {
    let mut fonts = fonts();
    let buffer = shape(&mut fonts, text, size, font);
    extent(&buffer, size)
}

/// The area that is drawn on, from the top left corner of the text. Letters of some fonts reach far
/// beyond their line.
pub fn ink(text: &str, size: f32, font: Font) -> Option<Rect> {
    let mut fonts = fonts();
    let buffer = shape(&mut fonts, text, size, font);
    let Fonts { system, cache, .. } = &mut *fonts;
    let mut area: Option<Rect> = None;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let glyph = glyph.physical((0., run.line_y), 1.);
            let Some(image) = cache.get_image(system, glyph.cache_key) else {
                continue;
            };
            let place = image.placement;
            if place.width == 0 || place.height == 0 {
                continue;
            }
            let part = Rect::new(
                (glyph.x + place.left) as f32,
                (glyph.y - place.top) as f32,
                place.width as f32,
                place.height as f32,
            );
            area = Some(area.map_or(part, |area| union(&area, &part)));
        }
    }
    area
}

/// Where the caret stands before the byte `index`: its left end and the top of its line.
pub fn caret(text: &str, size: f32, font: Font, index: usize) -> (f32, f32) {
    let (line, column) = split(text, index);
    let mut fonts = fonts();
    let buffer = shape(&mut fonts, text, size, font);
    let mut at = (0., line as f32 * size * LINE_HEIGHT);
    for run in buffer.layout_runs().filter(|run| run.line_i == line) {
        at.1 = run.line_top;
        at.0 = run
            .glyphs
            .iter()
            .find(|glyph| glyph.start >= column)
            .map_or(run.line_w, |glyph| glyph.x);
    }
    at
}

/// The byte a click at `x`, `y` puts the caret before.
pub fn index_at(text: &str, size: f32, font: Font, x: f32, y: f32) -> usize {
    let mut fonts = fonts();
    let buffer = shape(&mut fonts, text, size, font);
    let last = text.split('\n').count() - 1;
    let line = ((y / (size * LINE_HEIGHT)).max(0.) as usize).min(last);
    let start: usize = text.split('\n').take(line).map(|line| line.len() + 1).sum();
    let length = text.split('\n').nth(line).map_or(0, str::len);
    let column = buffer
        .layout_runs()
        .filter(|run| run.line_i == line)
        .flat_map(|run| run.glyphs.iter())
        .find(|glyph| glyph.x + glyph.w / 2. > x)
        .map_or(length, |glyph| glyph.start);
    start + column
}

/// The line a byte is in and its place in that line.
fn split(text: &str, index: usize) -> (usize, usize) {
    let before = &text[..index];
    (
        before.matches('\n').count(),
        index - before.rfind('\n').map_or(0, |at| at + 1),
    )
}

/// The text with a line break wherever a line would grow wider than `width`.
pub fn wrap(text: &str, size: f32, font: Font, width: f32) -> String {
    let mut fonts = fonts();
    let mut buffer = shape(&mut fonts, text, size, font);
    let system = &mut fonts.system;
    buffer.set_size(Some(width), None);
    buffer.shape_until_scroll(system, false);
    let lines: Vec<&str> = text.split('\n').collect();
    let mut wrapped: Vec<&str> = Vec::new();
    for run in buffer.layout_runs() {
        let line = lines.get(run.line_i).copied().unwrap_or_default();
        let from = run
            .glyphs
            .iter()
            .map(|glyph| glyph.start)
            .min()
            .unwrap_or(0);
        let to = run.glyphs.iter().map(|glyph| glyph.end).max().unwrap_or(0);
        wrapped.push(line[from..to].trim_end());
    }
    wrapped.join("\n")
}

/// Draws a text with its top left corner at `x`, `y`.
pub(crate) fn draw(
    target: &mut Pixmap,
    text: &str,
    size: f32,
    font: Font,
    (x, y): (f32, f32),
    color: Color,
) {
    draw_in(target, text, size, (font, WEIGHT), (x, y), color);
}

fn draw_in(
    target: &mut Pixmap,
    text: &str,
    size: f32,
    (font, weight): (Font, Weight),
    (x, y): (f32, f32),
    color: Color,
) {
    let mut fonts = fonts();
    let mut buffer = shape_in(&mut fonts, text, size, font, weight);
    let Fonts { system, cache, .. } = &mut *fonts;
    let (width, height) = (target.width() as i32, target.height() as i32);
    let (left, top) = (x.round() as i32, y.round() as i32);
    let pixels = target.data_mut();
    let [red, green, blue, alpha] = color;
    let ink = TextColor::rgba(red, green, blue, alpha);
    buffer.draw(system, cache, ink, |dx, dy, w, h, color| {
        let [red, green, blue, alpha] = color.as_rgba();
        for py in (top + dy).max(0)..(top + dy + h as i32).min(height) {
            for px in (left + dx).max(0)..(left + dx + w as i32).min(width) {
                let start = ((py * width + px) * 4) as usize;
                let under = &mut pixels[start..start + 4];
                let keep = 255 - u32::from(alpha);
                for (channel, ink) in under.iter_mut().zip([red, green, blue, 255]) {
                    let ink = u32::from(ink) * u32::from(alpha);
                    *channel = ((ink + u32::from(*channel) * keep + 127) / 255) as u8;
                }
            }
        }
    });
}

/// How thick the letters of a text on the screen are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Thickness {
    #[default]
    Plain,
    Bold,
}

impl Thickness {
    fn weight(self) -> Weight {
        match self {
            Self::Plain => Weight::NORMAL,
            Self::Bold => Weight::SEMIBOLD,
        }
    }

    /// Cuts a text into lines no wider than `width`, each with how wide it is.
    pub(crate) fn lines(self, text: &str, size: f32, width: f32) -> Vec<(String, f32)> {
        let mut fonts = fonts();
        let mut buffer = shape_in(&mut fonts, text, size, Font::default(), self.weight());
        buffer.set_size(Some(width), None);
        buffer.shape_until_scroll(&mut fonts.system, false);
        let whole: Vec<&str> = text.split('\n').collect();
        let runs = buffer.layout_runs().map(|run| {
            let line = whole.get(run.line_i).copied().unwrap_or_default();
            let from = run.glyphs.iter().map(|glyph| glyph.start).min();
            let to = run.glyphs.iter().map(|glyph| glyph.end).max();
            let part = line[from.unwrap_or(0)..to.unwrap_or(0)].trim_end();
            // The space at which a line was broken takes no room.
            let end = from.unwrap_or(0) + part.len();
            let seen = run.glyphs.iter().filter(|glyph| glyph.start < end);
            let width = seen.map(|glyph| glyph.x + glyph.w).fold(0., f32::max);
            (part.to_owned(), width)
        });
        runs.collect()
    }

    pub(crate) fn draw(
        self,
        target: &mut Pixmap,
        text: &str,
        size: f32,
        at: (f32, f32),
        color: Color,
    ) {
        let look = (Font::default(), self.weight());
        draw_in(target, text, size, look, at, color);
    }

    /// How many pixels the letters of a text fill.
    pub(crate) fn amount(self, text: &str, size: f32) -> f32 {
        let mut fonts = fonts();
        let mut buffer = shape_in(&mut fonts, text, size, Font::default(), self.weight());
        let Fonts { system, cache, .. } = &mut *fonts;
        let mut sum = 0.;
        buffer.draw(
            system,
            cache,
            TextColor::rgb(0, 0, 0),
            |_, _, w, h, color| {
                sum += f32::from(color.a()) / 255. * (w * h) as f32;
            },
        );
        sum
    }
}

fn fonts() -> MutexGuard<'static, Fonts> {
    FONTS
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn shape(fonts: &mut Fonts, text: &str, size: f32, font: Font) -> Buffer {
    shape_in(fonts, text, size, font, WEIGHT)
}

fn shape_in(fonts: &mut Fonts, text: &str, size: f32, font: Font, weight: Weight) -> Buffer {
    let usual = Attrs::new().family(Named::SansSerif).weight(weight);
    let cut = fonts.cuts.get(&font).copied();
    let system = &mut fonts.system;
    let own = cut
        .zip(font.0)
        .and_then(|(cut, name)| {
            let loaded = system.get_font(cut.id, cut.weight)?;
            Some((loaded, cut, name))
        })
        .map(|(loaded, cut, name)| {
            let attrs = Attrs::new()
                .family(Named::Name(name))
                .weight(cut.weight)
                .stretch(cut.stretch)
                .style(cut.style);
            (loaded, attrs)
        });
    let mut buffer = Buffer::new(system, Metrics::new(size, size * LINE_HEIGHT));
    buffer.set_size(None, None);
    match own {
        Some((loaded, own)) => {
            let parts = parts(text, &loaded);
            let parts = parts.into_iter().map(|(part, is_own)| {
                let attrs = if is_own { &own } else { &usual };
                (part, attrs.clone())
            });
            buffer.set_rich_text(parts, &usual, Shaping::Advanced, None);
        }
        None => buffer.set_text(text, &usual, Shaping::Advanced, None),
    }
    buffer.shape_until_scroll(system, false);
    buffer
}

/// Cuts a text where the letters that a font has begin and end. The usual font has the rest.
fn parts<'a>(text: &'a str, font: &Arc<Loaded>) -> Vec<(&'a str, bool)> {
    let letters = font.as_swash().charmap();
    let mut parts: Vec<(&str, bool)> = Vec::new();
    let mut start = 0;
    let mut current = None;
    for (index, letter) in text.char_indices() {
        // What does not show stays with the letters before it.
        if letter.is_control() || letter.is_whitespace() || is_joined(letter) {
            continue;
        }
        let is_own = letters.map(letter) != 0;
        if current.is_some_and(|current| current != is_own) {
            parts.push((&text[start..index], !is_own));
            start = index;
        }
        current = Some(is_own);
    }
    parts.push((&text[start..], current.unwrap_or(true)));
    parts
}

/// Whether a letter only changes the one before it, as the parts of an emoji do.
fn is_joined(letter: char) -> bool {
    matches!(letter, '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{300}'..='\u{36f}')
}

fn extent(buffer: &Buffer, size: f32) -> (f32, f32) {
    let (mut width, mut lines) = (0f32, 0);
    for run in buffer.layout_runs() {
        width = width.max(run.line_w);
        lines += 1;
    }
    (width, lines.max(1) as f32 * size * LINE_HEIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    const USUAL: Font = Font(None);

    #[test]
    fn every_font_that_can_be_chosen_is_the_one_that_is_drawn() {
        let families = families();
        assert!(!families.is_empty());
        let mut fonts = fonts();
        for family in families {
            let text = if family.is_chinese { "a这" } else { "a" };
            let buffer = shape(&mut fonts, text, 20., family.font);
            let used: BTreeSet<_> = buffer
                .layout_runs()
                .flat_map(|run| run.glyphs.iter())
                .map(|glyph| glyph.font_id)
                .collect();
            for id in used {
                let face = fonts.system.db().face(id).unwrap();
                let name = &face.families[0].0;
                assert_eq!(name, family.name, "{text} in {}", family.name);
            }
        }
    }

    #[test]
    fn letters_that_a_font_does_not_have_are_written_in_the_usual_one() {
        let Some(latin) = families().iter().find(|family| family.name == "Georgia") else {
            return;
        };
        let (text, mut fonts) = ("ab 这个。\ncd", fonts());
        let mut names = |font: Font| -> Vec<String> {
            let buffer = shape(&mut fonts, text, 20., font);
            let glyphs = buffer.layout_runs().flat_map(|run| run.glyphs.iter());
            let ids: Vec<ID> = glyphs.map(|glyph| glyph.font_id).collect();
            let face = |id| fonts.system.db().face(id).unwrap().post_script_name.clone();
            ids.into_iter().map(face).collect()
        };
        let (usual, own) = (names(USUAL), names(latin.font));
        assert_eq!(own.len(), 8);
        for (index, letter) in "ab 这个。cd".chars().enumerate() {
            match letter.is_ascii() {
                true => assert_eq!(own[index], "Georgia", "{letter}"),
                false => assert_eq!(own[index], usual[index], "{letter}"),
            }
        }
    }

    #[test]
    fn a_font_is_saved_by_its_name() {
        let font = Font::named("Georgia");
        assert_eq!(font, Font::named(&String::from("Georgia")));
        assert_eq!(serde_json::to_string(&font).unwrap(), "\"Georgia\"");
        assert_eq!(serde_json::to_string(&USUAL).unwrap(), "null");
        assert_eq!(serde_json::from_str::<Font>("\"Georgia\"").unwrap(), font);
        assert_eq!(serde_json::from_str::<Font>("null").unwrap(), USUAL);
    }

    #[test]
    fn a_font_that_is_not_there_is_replaced() {
        let missing = Font::named("No Such Font");
        assert!(measure("a这", 20., missing).0 > 20.);
        assert!(ink("a这", 20., missing).is_some());
        assert_eq!(ink(" ", 20., USUAL), None);
    }

    #[test]
    fn a_click_finds_the_place_the_caret_was_drawn_at() {
        let text = "截图 Snipeek\n第二行";
        for (index, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let (x, y) = caret(text, 20., USUAL, index);
            assert_eq!(
                index_at(text, 20., USUAL, x + 0.5, y + 5.),
                index,
                "byte {index} at {x}, {y}"
            );
        }
        assert_eq!(index_at(text, 20., USUAL, 500., 500.), text.len());
    }

    #[test]
    fn long_lines_are_broken_and_short_ones_kept() {
        let wrapped = wrap("one two three four\n\n五", 20., USUAL, 90.);
        assert!(
            wrapped.lines().count() > 3 && wrapped.ends_with("\n\n五"),
            "{wrapped:?}"
        );
        assert!(measure(&wrapped, 20., USUAL).0 <= 91.);
        assert_eq!(wrapped.replace('\n', " ").split_whitespace().count(), 5);
        assert_eq!(wrap("short", 20., USUAL, 500.), "short");
    }

    #[test]
    fn an_empty_text_still_has_a_line_to_type_in() {
        assert_eq!(measure("", 20., USUAL), (0., 26.));
        assert_eq!(caret("", 20., USUAL, 0), (0., 0.));
        assert_eq!(caret("a\n", 20., USUAL, 2), (0., 26.));
    }
}

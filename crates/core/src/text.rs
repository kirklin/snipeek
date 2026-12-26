//! Text on images, shaped with the fonts of the system.

use std::sync::{LazyLock, Mutex, MutexGuard};

use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use tiny_skia::Pixmap;

use crate::annotation::Color;

pub const LINE_HEIGHT: f32 = 1.3;

struct Fonts {
    system: FontSystem,
    cache: SwashCache,
}

static FONTS: LazyLock<Mutex<Fonts>> = LazyLock::new(|| {
    Mutex::new(Fonts {
        system: FontSystem::new(),
        cache: SwashCache::new(),
    })
});

/// Reads the fonts of the system, which takes a moment. Call early, off the main thread.
pub fn warm_up() {
    measure("永a", 16.);
}

/// The width and height of a text, in pixels.
pub fn measure(text: &str, size: f32) -> (f32, f32) {
    let mut fonts = fonts();
    let buffer = shape(&mut fonts.system, text, size);
    extent(&buffer, size)
}

/// Where the caret stands before the byte `index`: its left end and the top of its line.
pub fn caret(text: &str, size: f32, index: usize) -> (f32, f32) {
    let (line, column) = split(text, index);
    let mut fonts = fonts();
    let buffer = shape(&mut fonts.system, text, size);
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
pub fn index_at(text: &str, size: f32, x: f32, y: f32) -> usize {
    let mut fonts = fonts();
    let buffer = shape(&mut fonts.system, text, size);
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
pub fn wrap(text: &str, size: f32, width: f32) -> String {
    let mut fonts = fonts();
    let system = &mut fonts.system;
    let mut buffer = shape(system, text, size);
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
pub(crate) fn draw(target: &mut Pixmap, text: &str, size: f32, x: f32, y: f32, color: Color) {
    let mut fonts = fonts();
    let Fonts { system, cache } = &mut *fonts;
    let mut buffer = shape(system, text, size);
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

fn fonts() -> MutexGuard<'static, Fonts> {
    FONTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn shape(system: &mut FontSystem, text: &str, size: f32) -> Buffer {
    let mut buffer = Buffer::new(system, Metrics::new(size, size * LINE_HEIGHT));
    buffer.set_size(None, None);
    let attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::MEDIUM);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(system, false);
    buffer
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

    #[test]
    fn a_click_finds_the_place_the_caret_was_drawn_at() {
        let text = "截图 Snipeek\n第二行";
        for (index, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let (x, y) = caret(text, 20., index);
            assert_eq!(
                index_at(text, 20., x + 0.5, y + 5.),
                index,
                "byte {index} at {x}, {y}"
            );
        }
        assert_eq!(index_at(text, 20., 500., 500.), text.len());
    }

    #[test]
    fn long_lines_are_broken_and_short_ones_kept() {
        let wrapped = wrap("one two three four\n\n五", 20., 90.);
        assert!(
            wrapped.lines().count() > 3 && wrapped.ends_with("\n\n五"),
            "{wrapped:?}"
        );
        assert!(measure(&wrapped, 20.).0 <= 91.);
        assert_eq!(wrapped.replace('\n', " ").split_whitespace().count(), 5);
        assert_eq!(wrap("short", 20., 500.), "short");
    }

    #[test]
    fn an_empty_text_still_has_a_line_to_type_in() {
        assert_eq!(measure("", 20.), (0., 26.));
        assert_eq!(caret("", 20., 0), (0., 0.));
        assert_eq!(caret("a\n", 20., 2), (0., 26.));
    }
}

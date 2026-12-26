//! Pictures of things that are not pictures, so that they can be pinned as well.

use anyhow::Result;

use crate::annotation::{Annotation, Shape, Style};
use crate::color::Rgb;
use crate::text::Font;
use crate::{Bitmap, Point, render, text};

const SIZE: f32 = 14.;
const WIDEST: f32 = 560.;
const PADDING: f32 = 16.;
/// Longer texts are cut: a pin is a note, not a document.
const MOST_LETTERS: usize = 4000;

/// A text on a white card.
pub fn from_text(content: &str, scale: f32) -> Result<Bitmap> {
    let content: String = content
        .trim_end()
        .replace('\t', "    ")
        .chars()
        .take(MOST_LETTERS)
        .collect();
    let content = text::wrap(&content, SIZE * scale, Font::default(), WIDEST * scale);
    let (width, height) = text::measure(&content, SIZE * scale, Font::default());
    let padding = PADDING * scale;
    let (width, height) = (width + padding * 2., height + padding * 2.);
    card(
        &content,
        width.ceil(),
        height.ceil(),
        [255; 3],
        [24, 24, 27, 255],
        scale,
    )
}

/// A color with its value written on it.
pub fn from_color(color: Rgb, label: &str, scale: f32) -> Result<Bitmap> {
    let ink = render::readable_on([color[0], color[1], color[2], 255]);
    card(label, 160. * scale, 96. * scale, color, ink, scale)
}

fn card(
    content: &str,
    width: f32,
    height: f32,
    back: Rgb,
    ink: [u8; 4],
    scale: f32,
) -> Result<Bitmap> {
    let (columns, rows) = (width as u32, height as u32);
    let pixels = [back[0], back[1], back[2], 255].repeat((columns * rows) as usize);
    let base = Bitmap::new(columns, rows, scale, pixels)?;
    let at = Point::new(PADDING * scale, PADDING * scale);
    let shape = Shape::Text {
        at,
        text: content.into(),
        size: SIZE * scale,
        background: false,
        font: Font::default(),
    };
    let style = Style {
        color: ink,
        width: 0.,
        filled: false,
        ..Style::default()
    };
    render::flatten(
        &base,
        &[Annotation {
            id: 0,
            shape,
            style,
        }],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_as_large_as_its_text_and_no_wider_than_allowed() {
        let short = from_text("hi", 2.).unwrap();
        assert!(
            short.width < 140 && short.height < 110,
            "{}x{}",
            short.width,
            short.height
        );
        let long = from_text(&"很长的一段话 ".repeat(60), 2.).unwrap();
        assert!(long.width <= 1184 && long.height > 200);
        let color = from_color([200, 30, 40], "#C81E28", 2.).unwrap();
        assert_eq!(color.pixel(2, 2), Some([200, 30, 40, 255]));
    }
}

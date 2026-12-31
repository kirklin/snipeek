//! Putting a picture on a plain background, ready to share.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tiny_skia::{FillRule, FilterQuality, Paint, Pattern, Pixmap, SpreadMode, Transform};

use crate::annotation::Color;
use crate::render::{rounded, view};
use crate::{Bitmap, Rect};

/// Sizes are in points of the screen the picture came from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backdrop {
    pub color: Color,
    pub padding: f32,
    pub radius: f32,
    pub shadow: bool,
}

impl Default for Backdrop {
    fn default() -> Self {
        Self {
            color: [244, 244, 245, 255],
            padding: 48.,
            radius: 10.,
            shadow: true,
        }
    }
}

pub fn apply(image: &Bitmap, backdrop: &Backdrop) -> Result<Bitmap> {
    let scale = image.scale;
    let padding = (backdrop.padding * scale).round();
    let (width, height) = (image.width as f32, image.height as f32);
    let mut target = Pixmap::new(
        (width + padding * 2.) as u32,
        (height + padding * 2.) as u32,
    )
    .context("the picture is too large")?;
    let [red, green, blue, alpha] = backdrop.color;
    target.fill(tiny_skia::Color::from_rgba8(red, green, blue, alpha));
    let radius = backdrop.radius * scale;
    if backdrop.shadow && padding > 0. {
        // Many faint layers, each a little larger, add up to a soft edge.
        let (steps, reach) = (20, (padding * 0.75).min(36. * scale));
        let mut ink = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        ink.set_color_rgba8(0, 0, 0, 2);
        for step in 0..steps {
            let grow = reach * (step as f32 / steps as f32).powf(1.3);
            let area = Rect::new(
                padding - grow,
                padding - grow + 6. * scale,
                width + grow * 2.,
                height + grow * 2.,
            );
            let path = rounded(&area, radius + grow).context("an empty picture")?;
            target.fill_path(&path, &ink, FillRule::Winding, Transform::identity(), None);
        }
    }
    let place = Rect::new(padding, padding, width, height);
    let path = rounded(&place, radius).context("an empty picture")?;
    let picture = view(image).context("an empty picture")?;
    let at = Transform::from_translate(padding, padding);
    let shader = Pattern::new(picture, SpreadMode::Pad, FilterQuality::Nearest, 1., at);
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    target.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    let (width, height) = (target.width(), target.height());
    let framed = Bitmap::new(width, height, scale, target.take())?;
    let framed = framed.with_icc(image.icc.as_deref().cloned());
    Ok(framed.lit_like(image, (padding as u32, padding as u32), &[]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_sits_unchanged_in_the_middle() {
        let pixels = (0..80 * 60u32)
            .flat_map(|i| [i as u8, (i / 80) as u8, 9, 255])
            .collect();
        let image = Bitmap::new(80, 60, 2., pixels).unwrap();
        let backdrop = Backdrop {
            padding: 20.,
            radius: 6.,
            ..Backdrop::default()
        };
        let framed = apply(&image, &backdrop).unwrap();
        assert_eq!((framed.width, framed.height), (160, 140));
        assert_eq!(framed.pixel(80, 70), image.pixel(40, 30));
        assert_eq!(framed.pixel(0, 0), Some([244, 244, 245, 255]));
        // The corner is cut, and the shadow darkens what is right below the picture.
        assert_ne!(framed.pixel(40, 40), image.pixel(0, 0));
        assert!(framed.pixel(80, 102).unwrap()[0] < 235);
    }
}

//! The light a picture leaves out: how much brighter than its white the screen was.
//!
//! HDR photos and videos are brighter than white. A picture of eight bits a channel ends there, so
//! what lies above is kept beside it. Everything that draws goes on with the picture alone.

use std::sync::Arc;

use anyhow::{Context, Result, ensure};

use crate::annotation::Annotation;
use crate::{Bitmap, Rect};

/// More doublings of the light than any screen can show.
const MOST: f32 = 8.;

/// The light above the white of a picture, channel by channel.
pub struct Glow {
    /// As large as the picture. 0 is no brighter than that, and 255 is as often doubled as `stops`
    /// says.
    pub map: Bitmap,
    pub stops: f32,
}

impl Glow {
    pub fn new(map: Bitmap, stops: f32) -> Result<Self> {
        ensure!(
            stops > 0. && stops <= MOST,
            "{stops} doublings are too many"
        );
        Ok(Self { map, stops })
    }

    /// How many times brighter than in the picture each value of the map is.
    pub fn factors(&self) -> [f32; 256] {
        std::array::from_fn(|value| (value as f32 / 255. * self.stops).exp2())
    }

    fn is_dark(&self) -> bool {
        let lit = |pixel: &[u8; 4]| pixel[..3] != [0; 3];
        !self.map.pixels.as_chunks::<4>().0.iter().any(lit)
    }

    /// The bytes to keep in a file beside the picture.
    pub(crate) fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = self.stops.to_be_bytes().to_vec();
        bytes.extend(self.map.to_png()?);
        Ok(bytes)
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let (stops, map) = bytes.split_first_chunk().context("there is no map")?;
        Self::new(Bitmap::decode_plain(map, 1.)?, f32::from_be_bytes(*stops))
    }
}

impl Bitmap {
    /// The picture with its light, unless there is none or it belongs to a picture of another
    /// size.
    pub fn with_glow(mut self, glow: Option<Glow>) -> Self {
        let fits = |glow: &Glow| (glow.map.width, glow.map.height) == (self.width, self.height);
        self.glow = glow
            .filter(|glow| fits(glow) && !glow.is_dark())
            .map(Arc::new);
        self
    }

    /// The light of this picture after the same was done to it as to the picture.
    pub(crate) fn glow_after(&self, change: impl FnOnce(&Self) -> Result<Self>) -> Option<Glow> {
        let glow = self.glow.as_ref()?;
        Glow::new(change(&glow.map).ok()?, glow.stops).ok()
    }

    /// This picture with the light of the one it was made from, which lies at `left`, `top` of it.
    /// Only pixels that are still the same keep theirs, so nothing shines through what was drawn.
    /// Under marks that hide something there is none at all: what was too bright to be seen in the
    /// picture would come out in the light.
    pub(crate) fn lit_like(
        self,
        before: &Self,
        (left, top): (u32, u32),
        marks: &[Annotation],
    ) -> Self {
        let Some(glow) = &before.glow else {
            return self.with_glow(None);
        };
        let row = before.width as usize;
        let mut map = vec![0; self.pixels.len()];
        for y in 0..before.height as usize {
            let from = y * row * 4;
            let to = ((y + top as usize) * self.width as usize + left as usize) * 4;
            let before = before.pixels[from..][..row * 4].as_chunks::<4>().0;
            let after = self.pixels[to..][..row * 4].as_chunks::<4>().0;
            let light = glow.map.pixels[from..][..row * 4].as_chunks::<4>().0;
            let own = map[to..][..row * 4].as_chunks_mut::<4>().0;
            for (((own, light), after), before) in own.iter_mut().zip(light).zip(after).zip(before)
            {
                if after == before {
                    *own = *light;
                }
            }
        }
        for mark in marks.iter().filter(|mark| mark.shape.covers()) {
            let area = mark.bounds().translate(left as f32, top as f32);
            let whole = Rect::new(0., 0., self.width as f32, self.height as f32);
            let area = area.intersect(&whole);
            let (first, last) = (area.x.floor() as usize, area.right().ceil() as usize);
            for y in area.y.floor() as usize..area.bottom().ceil() as usize {
                let start = y * self.width as usize;
                map[(start + first) * 4..(start + last) * 4].fill(0);
            }
        }
        let map = Self::new(self.width, self.height, self.scale, map);
        let glow = map.and_then(|map| Glow::new(map, glow.stops)).ok();
        self.with_glow(glow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::{Shape, Style};
    use crate::backdrop::{self, Backdrop};
    use crate::{Point, render};

    /// A white picture whose right half is up to four times as bright.
    fn lit() -> Bitmap {
        let map = (0..40 * 20u32).flat_map(|at| {
            let light = if at % 40 < 20 { 0 } else { (at % 40 * 6) as u8 };
            [light, light, light / 2, 255]
        });
        let map = Bitmap::new(40, 20, 2., map.collect()).unwrap();
        let image = Bitmap::new(40, 20, 2., vec![255; 40 * 20 * 4]).unwrap();
        image.with_glow(Some(Glow::new(map, 2.).unwrap()))
    }

    fn light(image: &Bitmap, x: u32, y: u32) -> [u8; 3] {
        let glow = image.glow.as_ref().expect("there is light");
        let [red, green, blue, _] = glow.map.pixel(x, y).unwrap();
        [red, green, blue]
    }

    fn mark(shape: Shape) -> Annotation {
        let style = Style {
            color: [255, 0, 0, 255],
            width: 4.,
            ..Style::default()
        };
        Annotation {
            id: 1,
            shape,
            style,
        }
    }

    #[test]
    fn light_moves_with_the_picture() {
        let image = lit();
        assert_eq!(light(&image, 30, 5), [180, 180, 90]);
        let part = image.crop(Rect::new(25., 4., 10., 10.)).unwrap();
        assert_eq!(light(&part, 5, 1), [180, 180, 90]);
        // The left half has none, so a part of it is a plain picture.
        let plain = image.crop(Rect::new(0., 0., 20., 20.)).unwrap();
        assert!(plain.glow.is_none());
        assert_eq!(light(&image.flip(false), 9, 5), [180, 180, 90]);
        assert_eq!(light(&image.rotate(1), 14, 30), [180, 180, 90]);
        let (whole, _) = image.in_middle_of(60, 40).unwrap();
        assert_eq!(light(&whole, 40, 15), [180, 180, 90]);
        assert_eq!(light(&whole, 2, 2), [0; 3]);
        assert!(image.resize(20, 10).unwrap().glow.is_none());
    }

    #[test]
    fn only_what_was_not_drawn_on_shines() {
        let image = lit();
        let line = Shape::Line {
            from: Point::new(0., 10.),
            to: Point::new(40., 10.),
            bend: 0.,
        };
        let drawn = render::flatten(&image, &[mark(line)]).unwrap();
        assert_eq!(light(&drawn, 30, 10), [0; 3]);
        assert_eq!(light(&drawn, 30, 3), [180, 180, 90]);
    }

    #[test]
    fn nothing_hidden_comes_out_in_the_light() {
        // On plain white a mosaic changes no pixel, though the light has a pattern there.
        let image = lit();
        let rect = Rect::new(24., 4., 10., 10.);
        for shape in [
            Shape::Mosaic { rect, block: 4. },
            Shape::Blur { rect, radius: 3. },
        ] {
            let hidden = render::flatten(&image, &[mark(shape)]).unwrap();
            assert_eq!(hidden.pixels, image.pixels);
            for (x, y) in [(24, 4), (28, 9), (33, 13)] {
                assert_eq!(light(&hidden, x, y), [0; 3]);
            }
            assert_eq!(light(&hidden, 38, 17), light(&image, 38, 17));
        }
    }

    #[test]
    fn a_backdrop_does_not_shine() {
        let style = Backdrop {
            padding: 10.,
            radius: 4.,
            ..Backdrop::default()
        };
        let framed = backdrop::apply(&lit(), &style).unwrap();
        assert_eq!(light(&framed, 50, 25), [180, 180, 90]);
        assert_eq!(light(&framed, 70, 25), [0; 3]);
        // A corner of the picture is cut off.
        assert_eq!(light(&framed, 59, 20), [0; 3]);
    }

    #[test]
    fn light_is_kept_in_files_of_our_own_only() {
        let image = lit();
        let back = Bitmap::decode(&image.to_kept_png().unwrap(), 2.).unwrap();
        assert_eq!(back.pixels, image.pixels);
        assert_eq!(light(&back, 30, 5), [180, 180, 90]);
        assert_eq!(back.glow.unwrap().stops, 2.);
        let given = Bitmap::decode(&image.to_png().unwrap(), 2.).unwrap();
        assert!(given.glow.is_none());
        // Other programs read such a file as well.
        assert!(image::load_from_memory(&image.to_kept_png().unwrap()).is_ok());
    }

    #[test]
    fn damaged_light_is_left_out() {
        let mut bytes = lit().glow.unwrap().to_bytes().unwrap();
        assert!(Glow::from_bytes(&bytes).is_ok());
        bytes[..4].copy_from_slice(&f32::NAN.to_be_bytes());
        assert!(Glow::from_bytes(&bytes).is_err());
        assert!(Glow::from_bytes(&bytes[..3]).is_err());
        assert!(Glow::from_bytes(&bytes[..40]).is_err());
    }
}

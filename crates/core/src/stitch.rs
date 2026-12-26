//! Joining pictures of a page taken while it scrolls into one long picture.

use anyhow::{Result, ensure};

use crate::Bitmap;

/// Each row is compared by the average brightness of this many parts.
const PARTS: usize = 24;
/// The least number of rows two pictures must share to be joined.
const OVERLAP: usize = 24;
/// The average difference of rows that still counts as the same content.
const SAME: f32 = 2.5;

type Row = [f32; PARTS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joined {
    /// The page has moved on by this many rows.
    Added(usize),
    /// The page has not moved, or has moved back over what is already there.
    Nothing,
    /// The picture shares nothing with the one before it: the page moved too fast.
    Lost,
}

pub struct Stitcher {
    first: Bitmap,
    /// The long picture so far. It ends with the whole last picture, bars at its foot included.
    pixels: Vec<u8>,
    last: Vec<Row>,
}

impl Stitcher {
    pub fn new(first: Bitmap) -> Self {
        let last = rows(&first);
        Self {
            pixels: first.pixels.to_vec(),
            last,
            first,
        }
    }

    pub fn height(&self) -> usize {
        self.pixels.len() / self.stride()
    }

    fn stride(&self) -> usize {
        self.first.width as usize * 4
    }

    pub fn push(&mut self, next: &Bitmap) -> Result<Joined> {
        ensure!(
            (next.width, next.height) == (self.first.width, self.first.height),
            "the pictures differ in size"
        );
        let rows = rows(next);
        let height = rows.len();
        let still = |index: &usize| difference(&self.last[*index], &rows[*index]) < 0.5;
        // Bars that stay in place while the page moves under them.
        let head = (0..height).take_while(still).count();
        if head == height {
            return Ok(Joined::Nothing);
        }
        let foot = (0..height).rev().take_while(still).count();
        let body = head..height - foot;
        let Some(moved) = shift(&self.last[body.clone()], &rows[body]) else {
            return Ok(Joined::Lost);
        };
        if moved <= 0 {
            return Ok(Joined::Nothing);
        }
        let moved = moved as usize;
        let stride = self.stride();
        self.pixels.truncate(self.pixels.len() - foot * stride);
        self.pixels
            .extend_from_slice(&next.pixels[(height - foot - moved) * stride..]);
        self.last = rows;
        Ok(Joined::Added(moved))
    }

    /// The end of the long picture, made small.
    pub fn preview(&self, width: u32, most_rows: u32) -> Result<Bitmap> {
        let step = self.first.width as f32 / width as f32;
        let rows = ((self.height() as f32 / step) as u32).clamp(1, most_rows);
        let top = self.height() as f32 - rows as f32 * step;
        let pixel = |x: f32, y: f32| {
            let (x, y) = (x as usize, (y.max(0.) as usize).min(self.height() - 1));
            let start = y * self.stride() + x.min(self.first.width as usize - 1) * 4;
            [0, 1, 2, 3].map(|part| u32::from(self.pixels[start + part]))
        };
        let mut pixels = Vec::with_capacity((width * rows * 4) as usize);
        for row in 0..rows {
            for column in 0..width {
                // Nine samples of each small pixel keep text from breaking up.
                let mut sum = [0; 4];
                for sample in 0..9 {
                    let x = (column as f32 + (sample % 3) as f32 / 3.) * step;
                    let y = top + (row as f32 + (sample / 3) as f32 / 3.) * step;
                    let color = pixel(x, y);
                    (0..4).for_each(|part| sum[part] += color[part]);
                }
                pixels.extend(sum.map(|part| (part / 9) as u8));
            }
        }
        Bitmap::new(width, rows, self.first.scale / step, pixels)
    }

    pub fn finish(self) -> Result<Bitmap> {
        let height = self.height() as u32;
        let icc = self.first.icc.as_deref().cloned();
        Ok(Bitmap::new(self.first.width, height, self.first.scale, self.pixels)?.with_icc(icc))
    }
}

fn rows(image: &Bitmap) -> Vec<Row> {
    // The scroll bar at the right edge moves the other way.
    let width = image.width as usize;
    let used = (width - (16. * image.scale) as usize / 2)
        .max(width * 9 / 10)
        .max(1);
    image
        .pixels
        .chunks_exact(width * 4)
        .map(|line| {
            let pixels = &line.as_chunks::<4>().0[..used];
            std::array::from_fn(|part| {
                let (from, to) = (part * used / PARTS, ((part + 1) * used / PARTS).min(used));
                let sum: u32 = pixels[from..to]
                    .iter()
                    .map(|p| 2 * u32::from(p[0]) + 5 * u32::from(p[1]) + u32::from(p[2]))
                    .sum();
                sum as f32 / 8. / (to - from).max(1) as f32
            })
        })
        .collect()
}

fn difference(a: &Row, b: &Row) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / PARTS as f32
}

/// By how many rows `after` has moved up against `before`: the shift at which the rows both
/// have in common agree best. Of equally good ones the smallest wins, as in blank stretches.
fn shift(before: &[Row], after: &[Row]) -> Option<isize> {
    let height = before.len();
    let least = OVERLAP.min(height / 2).max(1);
    let mut best: Option<(f32, isize)> = None;
    for distance in 0..=(height.saturating_sub(least)) as isize {
        for moved in [distance, -distance] {
            let (upper, lower) = if moved >= 0 {
                (before, after)
            } else {
                (after, before)
            };
            let shared = height - distance as usize;
            let limit = best.map_or(SAME, |(cost, _)| cost) * shared as f32;
            let mut total = 0.;
            let pairs = upper[distance as usize..].iter().zip(&lower[..shared]);
            for (index, (a, b)) in pairs.enumerate() {
                total += difference(a, b);
                if index % 8 == 7 && total > limit {
                    break;
                }
            }
            let cost = total / shared as f32;
            if cost < SAME && best.is_none_or(|(least, _)| cost + 0.01 < least) {
                best = Some((cost, moved));
            }
        }
    }
    best.map(|(_, moved)| moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 120;

    /// A page whose rows all look different.
    fn page(height: usize) -> Vec<u8> {
        let mut seed = 7u32;
        let mut page = Vec::with_capacity(WIDTH * height * 4);
        for _ in 0..height {
            for x in 0..WIDTH {
                if x % 5 == 0 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                }
                let value = (seed >> 24) as u8;
                page.extend([value, value, value, 255]);
            }
        }
        page
    }

    fn view(page: &[u8], from: usize, height: usize) -> Bitmap {
        let part = page[from * WIDTH * 4..(from + height) * WIDTH * 4].to_vec();
        Bitmap::new(WIDTH as u32, height as u32, 2., part).unwrap()
    }

    /// Paints the first and last rows in one color, like bars that do not scroll.
    fn with_bars(image: Bitmap, head: usize, foot: usize) -> Bitmap {
        let mut pixels = image.pixels.to_vec();
        let (end, stride) = (pixels.len(), WIDTH * 4);
        pixels[..head * stride].fill(40);
        pixels[end - foot * stride..].fill(90);
        Bitmap::new(image.width, image.height, image.scale, pixels).unwrap()
    }

    #[test]
    fn a_scrolled_page_is_put_back_together() {
        let page = page(900);
        let mut stitcher = Stitcher::new(view(&page, 0, 300));
        for (from, added) in [(110, 110), (111, 1), (380, 269), (600, 220)] {
            assert_eq!(
                stitcher.push(&view(&page, from, 300)).unwrap(),
                Joined::Added(added)
            );
        }
        let image = stitcher.finish().unwrap();
        assert_eq!(image.height, 900);
        assert!(*image.pixels == page);
    }

    #[test]
    fn bars_that_stay_in_place_appear_once() {
        let page = page(700);
        let shot = |from| with_bars(view(&page, from, 300), 30, 20);
        let mut stitcher = Stitcher::new(shot(0));
        for from in [100, 250, 400] {
            assert!(matches!(
                stitcher.push(&shot(from)).unwrap(),
                Joined::Added(_)
            ));
        }
        let image = stitcher.finish().unwrap();
        assert!(*image.pixels == *with_bars(view(&page, 0, 700), 30, 20).pixels);
    }

    #[test]
    fn standing_still_scrolling_back_and_jumping_add_nothing() {
        let page = page(1200);
        let mut stitcher = Stitcher::new(view(&page, 200, 300));
        assert_eq!(
            stitcher.push(&view(&page, 200, 300)).unwrap(),
            Joined::Nothing
        );
        assert_eq!(
            stitcher.push(&view(&page, 120, 300)).unwrap(),
            Joined::Nothing
        );
        assert_eq!(stitcher.push(&view(&page, 800, 300)).unwrap(), Joined::Lost);
        // The page can be picked up again where it was lost.
        assert_eq!(
            stitcher.push(&view(&page, 290, 300)).unwrap(),
            Joined::Added(90)
        );
        assert_eq!(stitcher.height(), 390);
    }
}

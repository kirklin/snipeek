//! The mark of Snipeek: an arrow that drags out a selection. It is described by distances, so it is
//! sharp at every size, and laid out on the grid of the menu bar, where it is smallest.

use anyhow::Result;
use snipeek_core::Bitmap;

/// The pixels along each side of the icon in the menu bar. All measures below are in these.
const GRID: f32 = 36.;
/// The frame on both axes, from the outside of its line to the outside.
const FRAME: (f32, f32) = (2., 27.);
const LINE: f32 = 3.;
const CORNER: f32 = 6.;
const ARROW: [(f32, f32); 4] = [(18.6, 18.6), (33.1, 23.9), (26.4, 26.4), (23.9, 33.1)];
/// How far the corners of the arrow are rounded.
const ROUND: f32 = 1.;
/// The room between the arrow and the frame.
const GAP: f32 = 2.4;

/// The gray of the tile of the app icon.
pub const TILE: u8 = 24;
/// The same on a window that is as dark as the tile.
pub const TILE_ON_DARK: u8 = 46;
/// How large the mark is on the tile.
const MARK: f32 = 0.5;
/// How far the mark is moved to the right and down on the tile. With the arrow counted in full, the
/// frame hangs in the upper left; with the frame in the middle, the arrow falls out of the other
/// corner. This is halfway between the two.
const SHIFT: f32 = 1.75;

/// How far inside the mark a point is, both from -1 to 1 with y pointing down. Negative inside.
pub fn distance(x: f32, y: f32) -> f32 {
    let at = ((x + 1.) * GRID / 2., (y + 1.) * GRID / 2.);
    let arrow = to_polygon(at, &ARROW) - ROUND;
    let frame = to_frame(at).max(GAP - arrow);
    frame.min(arrow) * 2. / GRID
}

fn to_frame((x, y): (f32, f32)) -> f32 {
    let (middle, half) = ((FRAME.0 + FRAME.1) / 2., (FRAME.1 - FRAME.0) / 2.);
    let beyond = |along: f32| (along - middle).abs() - (half - CORNER);
    let (x, y) = (beyond(x), beyond(y));
    let outside = x.max(0.).hypot(y.max(0.)) + x.max(y).min(0.) - CORNER;
    outside.max(-LINE - outside)
}

fn to_polygon((x, y): (f32, f32), corners: &[(f32, f32)]) -> f32 {
    let (mut nearest, mut inside) = (f32::MAX, false);
    for (index, &(ax, ay)) in corners.iter().enumerate() {
        let (bx, by) = corners[(index + 1) % corners.len()];
        let (along, down) = (bx - ax, by - ay);
        let part = ((x - ax) * along + (y - ay) * down) / (along * along + down * down);
        let part = part.clamp(0., 1.);
        nearest = nearest.min((x - ax - along * part).hypot(y - ay - down * part));
        // Every side that a line to the right crosses leads in or out.
        if (ay > y) != (by > y) && x < ax + along * (y - ay) / down {
            inside = !inside;
        }
    }
    if inside { -nearest } else { nearest }
}

/// The mark as `size` rows of alpha values, with smooth edges.
pub fn mask(size: u32) -> Vec<u8> {
    let step = 2. / size as f32;
    (0..size * size)
        .map(|index| {
            let (column, row) = ((index % size) as f32, (index / size) as f32);
            let (x, y) = ((column + 0.5) * step - 1., (row + 0.5) * step - 1.);
            ((0.5 - distance(x, y) / step).clamp(0., 1.) * 255.) as u8
        })
        .collect()
}

/// The app icon: the mark in white on a dark tile with evenly rounded sides, on the grid of the Mac.
pub fn icon(size: u32, tile: u8) -> Result<Bitmap> {
    let back = f32::from(tile);
    let step = 2. / size as f32;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for row in 0..size {
        for column in 0..size {
            let (x, y) = (
                (column as f32 + 0.5) * step - 1.,
                (row as f32 + 0.5) * step - 1.,
            );
            // A superellipse, 824 of 1024 wide.
            let half = 824. / 1024.;
            let tile = ((x / half).abs().powf(5.) + (y / half).abs().powf(5.)).powf(0.2) - 1.;
            let inside = (0.5 - tile * half / step).clamp(0., 1.);
            let shift = SHIFT * 2. / GRID;
            let mark = distance(x / MARK - shift, y / MARK - shift) * MARK;
            let white = (0.5 - mark / step).clamp(0., 1.);
            let gray = ((back + (255. - back) * white) * inside).round() as u8;
            pixels.extend([gray, gray, gray, (inside * 255.).round() as u8]);
        }
    }
    Bitmap::new(size, size, 1., pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = GRID as usize;

    #[test]
    fn the_mark_is_even_across_its_diagonal_and_leaves_a_margin() {
        let mask = mask(SIZE as u32);
        for row in 0..SIZE {
            for column in 0..row {
                let (one, other) = (mask[row * SIZE + column], mask[column * SIZE + row]);
                assert!(one.abs_diff(other) <= 1, "{column}, {row}");
            }
        }
        let edges = mask[..SIZE].iter().chain(&mask[SIZE * (SIZE - 1)..]);
        assert!(edges.copied().all(|alpha| alpha == 0));
    }

    #[test]
    fn the_frame_and_the_whole_mark_are_equally_far_from_the_middle_of_the_tile() {
        const WIDE: usize = 1024;
        let icon = icon(WIDE as u32, TILE).unwrap();
        let is_white = |column: usize| {
            let mut rows = (0..WIDE).map(|row| icon.pixels[(row * WIDE + column) * 4]);
            rows.any(|gray| gray > 128)
        };
        let first = (0..WIDE).find(|column| is_white(*column)).unwrap() as f32;
        let last = (0..WIDE).rfind(|column| is_white(*column)).unwrap() as f32;
        let frame = (FRAME.1 - FRAME.0) / GRID * WIDE as f32 * MARK;
        let middle = (WIDE as f32 - 1.) / 2.;
        let (before, after) = (middle - (first + frame / 2.), (first + last) / 2. - middle);
        assert!((before - after).abs() <= 2., "{before}, {after}");
    }

    #[test]
    fn the_frame_is_sharp_in_the_menu_bar_and_open_at_the_arrow() {
        let mask = mask(SIZE as u32);
        let row: Vec<u8> = mask[SIZE * 12..][..8].to_vec();
        assert_eq!(row, [0, 0, 255, 255, 255, 0, 0, 0]);
        // Along the lower line of the frame, there is a gap before the arrow.
        let lower = &mask[SIZE * 25..][..SIZE];
        let gap = lower[10..24].iter().filter(|alpha| **alpha == 0).count();
        assert!(gap >= 2, "{lower:?}");
    }
}

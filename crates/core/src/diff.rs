//! Comparing a design with what was built from it.

use anyhow::{Result, ensure};

use crate::{Bitmap, Rect};

const CELL: usize = 16;

pub struct Diff {
    /// Clear where the images agree, red where they do not.
    pub overlay: Bitmap,
    /// The share of pixels that differ, from 0 to 1.
    pub changed: f32,
    /// The places that differ, neighboring ones joined, the largest first.
    pub regions: Vec<Rect>,
}

/// Compares two images pixel by pixel from their top left corners, over the area both have.
pub fn compare(a: &Bitmap, b: &Bitmap, tolerance: u8) -> Result<Diff> {
    let (width, height) = (
        a.width.min(b.width) as usize,
        a.height.min(b.height) as usize,
    );
    ensure!(
        width > 0 && height > 0,
        "an empty image has nothing to compare"
    );
    let (columns, rows) = (width.div_ceil(CELL), height.div_ceil(CELL));
    let mut overlay = vec![0; width * height * 4];
    let mut cells = vec![false; columns * rows];
    let mut changed = 0usize;
    let line = |image: &Bitmap, y: usize| {
        let start = y * image.width as usize * 4;
        start..start + width * 4
    };
    for y in 0..height {
        let left = a.pixels[line(a, y)].as_chunks::<4>().0;
        let right = b.pixels[line(b, y)].as_chunks::<4>().0;
        for (x, (left, right)) in left.iter().zip(right).enumerate() {
            let distance = left
                .iter()
                .zip(right)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            if distance > tolerance {
                changed += 1;
                cells[y / CELL * columns + x / CELL] = true;
                // Stronger where the difference is larger, and never too faint to see.
                let alpha = 110 + (u16::from(distance) * 110 / 255) as u8;
                let start = (y * width + x) * 4;
                overlay[start..start + 4].copy_from_slice(&[alpha, 0, 0, alpha]);
            }
        }
    }
    let area = Rect::new(0., 0., width as f32, height as f32);
    let mut regions: Vec<Rect> = join(cells, columns, rows)
        .into_iter()
        .map(|region| region.intersect(&area))
        .collect();
    regions.sort_by(|a, b| (b.width * b.height).total_cmp(&(a.width * a.height)));
    Ok(Diff {
        overlay: Bitmap::new(width as u32, height as u32, a.scale, overlay)?,
        changed: changed as f32 / (width * height) as f32,
        regions,
    })
}

/// Rectangles around the groups of marked cells that touch each other.
fn join(mut cells: Vec<bool>, columns: usize, rows: usize) -> Vec<Rect> {
    let mut regions = Vec::new();
    let mut queue = Vec::new();
    for start in 0..cells.len() {
        if !std::mem::take(&mut cells[start]) {
            continue;
        }
        queue.push(start);
        let (mut left, mut top, mut right, mut bottom) = (columns, rows, 0, 0);
        while let Some(cell) = queue.pop() {
            let (x, y) = (cell % columns, cell / columns);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
            for ny in y.saturating_sub(1)..(y + 2).min(rows) {
                for nx in x.saturating_sub(1)..(x + 2).min(columns) {
                    if std::mem::take(&mut cells[ny * columns + nx]) {
                        queue.push(ny * columns + nx);
                    }
                }
            }
        }
        let cell = CELL as f32;
        regions.push(
            Rect::new(
                left as f32,
                top as f32,
                (right - left) as f32,
                (bottom - top) as f32,
            )
            .scale(cell),
        );
    }
    regions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_boxes(boxes: &[Rect]) -> Bitmap {
        let mut pixels = vec![255; 200 * 100 * 4];
        for area in boxes {
            for y in area.y as usize..area.bottom() as usize {
                for x in area.x as usize..area.right() as usize {
                    pixels[(y * 200 + x) * 4..][..3].copy_from_slice(&[0; 3]);
                }
            }
        }
        Bitmap::new(200, 100, 2., pixels).unwrap()
    }

    #[test]
    fn equal_images_have_no_difference() {
        let image = with_boxes(&[Rect::new(5., 5., 20., 20.)]);
        let diff = compare(&image, &image, 0).unwrap();
        assert_eq!((diff.changed, diff.regions.len()), (0., 0));
        assert!(diff.overlay.pixels.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn separate_changes_become_separate_regions() {
        let changes = [Rect::new(0., 0., 40., 40.), Rect::new(150., 80., 10., 10.)];
        let diff = compare(&with_boxes(&[]), &with_boxes(&changes), 10).unwrap();
        assert_eq!(diff.regions.len(), 2);
        assert_eq!(diff.regions[0], Rect::new(0., 0., 48., 48.));
        assert!((diff.changed - 1700. / 20000.).abs() < 1e-6);
        assert_eq!(diff.overlay.pixel(100, 50), Some([0; 4]));
        assert_eq!(diff.overlay.pixel(10, 10), Some([220, 0, 0, 220]));
    }

    #[test]
    fn small_differences_are_let_through() {
        let gray = Bitmap::new(200, 100, 2., [250, 250, 250, 255].repeat(20000)).unwrap();
        assert_eq!(compare(&with_boxes(&[]), &gray, 10).unwrap().changed, 0.);
    }
}

//! Finding edges in an image, to measure gaps and to fit a selection to what it holds.

use crate::{Bitmap, Rect};

/// How far one can go from a pixel before the color changes, itself included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub left: u32,
    pub top: u32,
    /// One past the last pixel of the same color.
    pub right: u32,
    pub bottom: u32,
}

impl Gap {
    pub fn width(&self) -> u32 {
        self.right - self.left
    }

    pub fn height(&self) -> u32 {
        self.bottom - self.top
    }
}

/// Looks left, right, up and down from a pixel for the nearest edges.
pub fn gap(image: &Bitmap, x: u32, y: u32, tolerance: u8) -> Option<Gap> {
    let start = image.pixel(x, y)?;
    let same = |x: u32, y: u32| {
        image
            .pixel(x, y)
            .is_some_and(|pixel| close(pixel, start, tolerance))
    };
    let mut gap = Gap {
        left: x,
        top: y,
        right: x + 1,
        bottom: y + 1,
    };
    while gap.left > 0 && same(gap.left - 1, y) {
        gap.left -= 1;
    }
    while same(gap.right, y) {
        gap.right += 1;
    }
    while gap.top > 0 && same(x, gap.top - 1) {
        gap.top -= 1;
    }
    while same(x, gap.bottom) {
        gap.bottom += 1;
    }
    Some(gap)
}

/// Cuts the even border off an area, down to what stands out from it. Nothing comes back when
/// the area is all one color or its border is not even.
pub fn fit(image: &Bitmap, area: Rect, tolerance: u8) -> Option<Rect> {
    let area = area.intersect(&Rect::new(0., 0., image.width as f32, image.height as f32));
    if area.width < 1. || area.height < 1. {
        return None;
    }
    let (mut left, mut top) = (area.x.round() as u32, area.y.round() as u32);
    let mut right = (area.right().round() as u32).min(image.width);
    let mut bottom = (area.bottom().round() as u32).min(image.height);
    if left >= right || top >= bottom {
        return None;
    }
    let border = image.pixel(left, top)?;
    let even = |x, y| {
        image
            .pixel(x, y)
            .is_some_and(|pixel| close(pixel, border, tolerance))
    };
    let row = |y, left, right| (left..right).all(|x| even(x, y));
    let column = |x, top, bottom| (top..bottom).all(|y| even(x, y));
    while top < bottom && row(top, left, right) {
        top += 1;
    }
    if top == bottom {
        return None;
    }
    while row(bottom - 1, left, right) {
        bottom -= 1;
    }
    while column(left, top, bottom) {
        left += 1;
    }
    while column(right - 1, top, bottom) {
        right -= 1;
    }
    let fitted = Rect::new(
        left as f32,
        top as f32,
        (right - left) as f32,
        (bottom - top) as f32,
    );
    (fitted != area).then_some(fitted)
}

fn close(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// White with a black box from 10,20 to 30,25.
    fn boxed() -> Bitmap {
        let pixels = (0..50 * 50)
            .flat_map(|i| {
                let inside = (10..30).contains(&(i % 50)) && (20..25).contains(&(i / 50));
                if inside { [0, 0, 0, 255] } else { [255; 4] }
            })
            .collect();
        Bitmap::new(50, 50, 1., pixels).unwrap()
    }

    #[test]
    fn a_gap_ends_where_the_color_changes() {
        let inside = gap(&boxed(), 15, 22, 8).unwrap();
        assert_eq!(
            inside,
            Gap {
                left: 10,
                top: 20,
                right: 30,
                bottom: 25
            }
        );
        let above = gap(&boxed(), 15, 5, 8).unwrap();
        assert_eq!((above.width(), above.height()), (50, 20));
        assert_eq!(gap(&boxed(), 50, 0, 8), None);
    }

    #[test]
    fn a_selection_fits_itself_to_its_content() {
        let around = Rect::new(3., 12., 40., 30.);
        assert_eq!(fit(&boxed(), around, 8), Some(Rect::new(10., 20., 20., 5.)));
        assert_eq!(fit(&boxed(), Rect::new(0., 30., 20., 10.), 8), None);
        assert_eq!(fit(&boxed(), Rect::new(10., 20., 20., 5.), 8), None);
    }
}

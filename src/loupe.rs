//! The pixels around the mouse, large enough to tell apart.

use gpui::{App, Bounds, Canvas, Pixels, Window, canvas, fill};
use snipeek_core::{Bitmap, Point, Rect};

use crate::editor::paint_frame;
use crate::surface::place;
use crate::toolbar::rgb_of;

/// Shows `grid` columns and rows of pixels, each `cell` points wide, with the one at `at` framed
/// in the middle.
pub fn cells(base: &Bitmap, at: Point, grid: (i32, i32), cell: f32) -> Canvas<()> {
    let base = base.clone();
    let (x, y) = (at.x.floor() as i32, at.y.floor() as i32);
    let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
        for row in 0..grid.1 {
            for column in 0..grid.0 {
                let (left, top) = (x + column - grid.0 / 2, y + row - grid.1 / 2);
                let inside = left >= 0 && top >= 0;
                let pixel = inside.then(|| base.pixel(left as u32, top as u32));
                let color = rgb_of(pixel.flatten().unwrap_or([30, 30, 32, 255]));
                let at = Rect::new(column as f32, row as f32, 1., 1.);
                window.paint_quad(fill(place(&at, bounds.origin, cell), color));
            }
        }
        let middle = Rect::new((grid.0 / 2) as f32, (grid.1 / 2) as f32, 1., 1.);
        paint_frame(place(&middle, bounds.origin, cell), window);
    };
    canvas(|_, _, _| (), paint)
}

//! Pictures on their way to the screen.

use std::sync::Arc;

use gpui::{App, Bounds, Corners, Pixels, Point, RenderImage, Window, point, px, size};
use image::{Frame, RgbaImage};
use snipeek_core::{Bitmap, Rect};

/// The graphics card takes pictures up to a certain size, so long ones go there in pieces.
const PIECE: u32 = 4096;

/// A picture on the graphics card.
#[derive(Clone)]
pub struct Surface {
    pieces: Vec<(Rect, Arc<RenderImage>)>,
}

impl Surface {
    pub fn new(image: &Bitmap) -> Self {
        let (columns, rows) = (image.width.div_ceil(PIECE), image.height.div_ceil(PIECE));
        let piece = PIECE as f32;
        let pieces = (0..rows)
            .flat_map(|row| (0..columns).map(move |column| (column as f32, row as f32)))
            .filter_map(|(column, row)| {
                let area = Rect::new(column * piece, row * piece, piece, piece);
                let part = if columns == 1 && rows == 1 {
                    image.clone()
                } else {
                    image.crop(area).ok()?
                };
                let area = Rect::new(area.x, area.y, part.width as f32, part.height as f32);
                let pixels = RgbaImage::from_raw(part.width, part.height, part.to_bgra())?;
                Some((area, Arc::new(RenderImage::new([Frame::new(pixels)]))))
            })
            .collect();
        Self { pieces }
    }

    /// The width and height of the picture in its own pixels.
    pub fn size(&self) -> (f32, f32) {
        let far = |side: fn(&Rect) -> f32| {
            self.pieces
                .iter()
                .map(|(area, _)| side(area))
                .fold(0., f32::max)
        };
        (far(Rect::right), far(Rect::bottom))
    }

    /// Draws what of the picture lies in `area`, whose corners are round.
    pub fn paint_in(
        &self,
        area: Bounds<Pixels>,
        radius: f32,
        origin: Point<Pixels>,
        zoom: f32,
        window: &mut Window,
    ) {
        let (width, height) = self.size();
        let whole = place(&Rect::new(0., 0., width, height), origin, zoom);
        // The corners of a picture in pieces are not those of the pieces.
        let radius = if self.pieces.len() == 1 { radius } else { 0. };
        for (part, image) in &self.pieces {
            let bounds = place(part, origin, zoom);
            let corners = Corners::all(px(radius));
            let seen = area.intersect(&whole);
            let _ = window.paint_image(seen, bounds, corners, image.clone(), 0, false);
        }
    }

    /// Draws the picture with its corner at `origin` and each of its pixels `zoom` points wide.
    pub fn paint(&self, origin: Point<Pixels>, zoom: f32, window: &mut Window) {
        for (area, image) in &self.pieces {
            let bounds = place(area, origin, zoom);
            // Fails only for pictures larger than the pieces are.
            let _ = window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false);
        }
    }

    /// Draws a part that begins at `x`, `y` of the picture at `origin`, on whole pixels of the screen
    /// like everything placed with [`place_whole`].
    pub fn paint_part(
        &self,
        (x, y): (f32, f32),
        origin: Point<Pixels>,
        zoom: f32,
        window: &mut Window,
    ) {
        for (area, image) in &self.pieces {
            let bounds = place_whole(&area.translate(x, y), origin, zoom, window);
            let _ = window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false);
        }
    }

    /// Frees the memory of the graphics card, which happens only when asked for.
    pub fn release(&self, window: &mut Window, cx: &mut App) {
        for (_, image) in &self.pieces {
            cx.drop_image(image.clone(), Some(window));
        }
    }
}

/// The point of a picture that is at a place on the screen.
pub fn locate(at: Point<Pixels>, origin: Point<Pixels>, zoom: f32) -> snipeek_core::Point {
    snipeek_core::Point::new(
        (at.x - origin.x).as_f32() / zoom,
        (at.y - origin.y).as_f32() / zoom,
    )
}

/// Like [`place`], on the nearest whole pixels of the screen. Between areas that end inside of a
/// pixel there would be a faint line.
pub fn place_whole(
    area: &Rect,
    origin: Point<Pixels>,
    zoom: f32,
    window: &Window,
) -> Bounds<Pixels> {
    let scale = window.scale_factor();
    let whole = |at: Pixels| px((at.as_f32() * scale).round() / scale);
    let bounds = place(area, origin, zoom);
    Bounds::from_corners(
        point(whole(bounds.left()), whole(bounds.top())),
        point(whole(bounds.right()), whole(bounds.bottom())),
    )
}

/// An area of a picture on the screen.
pub fn place(area: &Rect, origin: Point<Pixels>, zoom: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(origin.x + px(area.x * zoom), origin.y + px(area.y * zoom)),
        size(px(area.width * zoom), px(area.height * zoom)),
    )
}

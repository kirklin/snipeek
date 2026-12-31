use std::io::Cursor;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, RgbaImage};

use crate::Rect;
use crate::glow::Glow;

/// The chunk of a PNG that has the light above white. By its name other programs know that they
/// may pass over it, and that it is worth nothing once the pixels are changed.
const GLOW: &[u8; 4] = b"glOW";

/// An image in memory: RGBA, eight bits a channel, color multiplied by alpha.
///
/// The pixels stay in the color space they were captured in, described by `icc`, so a copy looks
/// the same as the screen it came from.
#[derive(Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /// How many pixels make up a point on the screen the image came from.
    pub scale: f32,
    pub pixels: Arc<Vec<u8>>,
    pub icc: Option<Arc<Vec<u8>>>,
    /// How much brighter than this the screen was, where it showed HDR.
    pub glow: Option<Arc<Glow>>,
}

impl Bitmap {
    pub fn new(width: u32, height: u32, scale: f32, pixels: Vec<u8>) -> Result<Self> {
        ensure!(
            pixels.len() == width as usize * height as usize * 4,
            "a {width}x{height} image needs {} bytes, not {}",
            width as usize * height as usize * 4,
            pixels.len()
        );
        Ok(Self {
            width,
            height,
            scale,
            pixels: Arc::new(pixels),
            icc: None,
            glow: None,
        })
    }

    pub fn with_icc(mut self, icc: Option<Vec<u8>>) -> Self {
        self.icc = icc.map(Arc::new);
        self
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels[start..start + 4].try_into().ok()
    }

    /// The part of the image inside `area`, given in pixels and cut to the image.
    pub fn crop(&self, area: Rect) -> Result<Self> {
        let area = area.intersect(&Rect::new(0., 0., self.width as f32, self.height as f32));
        ensure!(!area.is_empty(), "the area is outside the image");
        let (left, top) = (area.x.round() as usize, area.y.round() as usize);
        let width = (area.right().round() as usize).saturating_sub(left);
        let height = (area.bottom().round() as usize).saturating_sub(top);
        ensure!(width > 0 && height > 0, "the area is smaller than a pixel");
        let stride = self.width as usize * 4;
        let mut pixels = Vec::with_capacity(width * height * 4);
        for row in top..top + height {
            let start = row * stride + left * 4;
            pixels.extend_from_slice(&self.pixels[start..start + width * 4]);
        }
        let part = Self {
            width: width as u32,
            height: height as u32,
            scale: self.scale,
            pixels: Arc::new(pixels),
            icc: self.icc.clone(),
            glow: None,
        };
        Ok(part.with_glow(self.glow_after(|map| map.crop(area))))
    }

    /// The image in the middle of a larger one that is empty around it, and where it lies there.
    pub fn in_middle_of(&self, width: u32, height: u32) -> Result<(Self, Rect)> {
        ensure!(
            self.width <= width && self.height <= height,
            "a {}x{} image does not fit into {width}x{height}",
            self.width,
            self.height
        );
        let (left, top) = ((width - self.width) / 2, (height - self.height) / 2);
        let (row, stride) = (self.width as usize * 4, width as usize * 4);
        let mut pixels = vec![0; stride * height as usize];
        let rows = pixels.chunks_exact_mut(stride).skip(top as usize);
        for (to, from) in rows.zip(self.pixels.chunks_exact(row)) {
            to[left as usize * 4..][..row].copy_from_slice(from);
        }
        let mut whole = Self::new(width, height, self.scale, pixels)?;
        whole.icc = self.icc.clone();
        let glow = self.glow_after(|map| Ok(map.in_middle_of(width, height)?.0));
        let whole = whole.with_glow(glow);
        let area = Rect::new(
            left as f32,
            top as f32,
            self.width as f32,
            self.height as f32,
        );
        Ok((whole, area))
    }

    pub fn to_png(&self) -> Result<Vec<u8>> {
        let mut png = Vec::new();
        let mut encoder =
            PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive);
        if let Some(icc) = &self.icc {
            encoder
                .set_icc_profile(icc.to_vec())
                .context("PNG takes no color profile")?;
        }
        encoder.write_image(
            &self.straight_pixels(),
            self.width,
            self.height,
            ExtendedColorType::Rgba8,
        )?;
        write_density(&mut png, self.scale);
        Ok(png)
    }

    /// A PNG that also has the light above white, for files that stay with Snipeek.
    pub fn to_kept_png(&self) -> Result<Vec<u8>> {
        let mut png = self.to_png()?;
        if let Some(glow) = &self.glow {
            insert(&mut png, GLOW, &glow.to_bytes()?);
        }
        Ok(png)
    }

    /// A smaller file than a PNG that is as exact.
    pub fn to_webp(&self) -> Result<Vec<u8>> {
        let mut webp = Vec::new();
        let mut encoder = WebPEncoder::new_lossless(&mut webp);
        if let Some(icc) = &self.icc {
            encoder
                .set_icc_profile(icc.to_vec())
                .context("WebP takes no color profile")?;
        }
        let pixels = self.straight_pixels();
        encoder.write_image(&pixels, self.width, self.height, ExtendedColorType::Rgba8)?;
        Ok(webp)
    }

    /// A smaller file than a PNG that is not quite exact. What was transparent becomes white.
    /// `quality` is from 1 to 100.
    pub fn to_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, quality.clamp(1, 100));
        encoder.set_pixel_density(PixelDensity::dpi((self.scale * 72.).round() as u16));
        if let Some(icc) = &self.icc {
            encoder
                .set_icc_profile(icc.to_vec())
                .context("JPEG takes no color profile")?;
        }
        let whole = self.on_white();
        let pixels = whole.pixels.as_chunks::<4>().0.iter();
        let pixels: Vec<u8> = pixels
            .flat_map(|[red, green, blue, _]| [*red, *green, *blue])
            .collect();
        encoder.write_image(&pixels, self.width, self.height, ExtendedColorType::Rgb8)?;
        Ok(jpeg)
    }

    /// The image on white, for files that have nothing transparent.
    pub fn on_white(&self) -> Self {
        let mut pixels = self.pixels.to_vec();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let rest = 255 - pixel[3];
            *pixel = pixel.map(|channel| channel.saturating_add(rest));
        }
        Self {
            pixels: Arc::new(pixels),
            ..self.clone()
        }
    }

    /// Reads an image file. Files do not say how dense they are, so `scale` is up to the caller.
    pub fn decode(bytes: &[u8], scale: f32) -> Result<Self> {
        let image = Self::decode_plain(bytes, scale)?;
        // Without it the picture is still worth something.
        let glow = chunk(bytes, GLOW).and_then(|glow| Glow::from_bytes(glow).ok());
        Ok(image.with_glow(glow))
    }

    pub(crate) fn decode_plain(bytes: &[u8], scale: f32) -> Result<Self> {
        let mut decoder = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()?
            .into_decoder()?;
        let icc = decoder.icc_profile()?;
        let image: RgbaImage = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
        let (width, height) = image.dimensions();
        let mut pixels = image.into_raw();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            if alpha < 255 {
                for channel in &mut pixel[..3] {
                    *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                }
            }
        }
        Ok(Self::new(width, height, scale, pixels)?.with_icc(icc))
    }

    /// The pixels with color no longer multiplied by alpha, as image files store them.
    pub fn straight_pixels(&self) -> Vec<u8> {
        let mut pixels = self.pixels.to_vec();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            if alpha > 0 && alpha < 255 {
                for channel in &mut pixel[..3] {
                    *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        pixels
    }
}

impl Bitmap {
    /// The image turned right by some quarters of a circle.
    pub fn rotate(&self, quarters: u32) -> Self {
        let (width, height) = (self.width as usize, self.height as usize);
        let turned = quarters % 2 == 1;
        let (columns, rows) = if turned {
            (height, width)
        } else {
            (width, height)
        };
        self.rearrange(columns, rows, |x, y| match quarters % 4 {
            0 => (x, y),
            1 => (y, height - 1 - x),
            2 => (width - 1 - x, height - 1 - y),
            _ => (width - 1 - y, x),
        })
    }

    pub fn flip(&self, vertical: bool) -> Self {
        let (width, height) = (self.width as usize, self.height as usize);
        self.rearrange(width, height, |x, y| {
            if vertical {
                (x, height - 1 - y)
            } else {
                (width - 1 - x, y)
            }
        })
    }

    /// The image in another size, each pixel the average of what it covers.
    pub fn resize(&self, width: u32, height: u32) -> Result<Self> {
        let source = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
            self.width,
            self.height,
            &self.pixels,
        )
        .context("an odd image size")?;
        let filter = image::imageops::FilterType::Triangle;
        let resized = image::imageops::resize(&source, width.max(1), height.max(1), filter);
        Ok(Self {
            width: width.max(1),
            height: height.max(1),
            scale: self.scale * width as f32 / self.width as f32,
            pixels: Arc::new(resized.into_raw()),
            icc: self.icc.clone(),
            glow: None,
        })
    }

    fn rearrange(
        &self,
        columns: usize,
        rows: usize,
        from: impl Fn(usize, usize) -> (usize, usize) + Copy,
    ) -> Self {
        let source = self.pixels.as_chunks::<4>().0;
        let mut pixels = Vec::with_capacity(self.pixels.len());
        for y in 0..rows {
            for x in 0..columns {
                let (x, y) = from(x, y);
                pixels.extend_from_slice(&source[y * self.width as usize + x]);
            }
        }
        let image = Self {
            width: columns as u32,
            height: rows as u32,
            scale: self.scale,
            pixels: Arc::new(pixels),
            icc: self.icc.clone(),
            glow: None,
        };
        image.with_glow(self.glow_after(|map| Ok(map.rearrange(columns, rows, from))))
    }
}

/// Notes in a PNG how dense its pixels are, so a capture of a Retina display opens at the size it
/// had on screen.
fn write_density(png: &mut Vec<u8>, scale: f32) {
    let per_meter = ((72. * scale / 0.0254).round() as u32).to_be_bytes();
    insert(png, b"pHYs", &[&per_meter[..], &per_meter, &[1]].concat());
}

/// Puts a chunk into a PNG.
fn insert(png: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    // The signature and the header, which always comes first, take up 33 bytes.
    const AFTER_HEADER: usize = 33;
    let chunk = [name, data].concat();
    let check = !chunk.iter().fold(u32::MAX, |mut check, byte| {
        check ^= u32::from(*byte);
        for _ in 0..8 {
            check = (check >> 1) ^ (0xEDB8_8320 & (check & 1).wrapping_neg());
        }
        check
    });
    let length = (data.len() as u32).to_be_bytes();
    let bytes = [&length[..], &chunk, &check.to_be_bytes()].concat();
    png.splice(AFTER_HEADER..AFTER_HEADER, bytes);
}

/// What a PNG has in the first chunk of a name.
fn chunk<'a>(png: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let mut rest = png.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    loop {
        let (length, after) = rest.split_first_chunk()?;
        let (own, after) = after.split_first_chunk::<4>()?;
        let (data, after) = after.split_at_checked(u32::from_be_bytes(*length) as usize)?;
        if own == name {
            return Some(data);
        }
        rest = after.get(4..)?;
    }
}

impl Bitmap {
    /// The pixels as the screen wants them: blue first, color not multiplied by alpha.
    pub fn to_bgra(&self) -> Vec<u8> {
        let mut pixels = self.pixels.to_vec();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let [red, green, blue, alpha] = *pixel;
            *pixel = if alpha == 255 || alpha == 0 {
                [blue, green, red, alpha]
            } else {
                let whole = |channel: u8| {
                    ((u16::from(channel) * 255 + u16::from(alpha) / 2) / u16::from(alpha)).min(255)
                        as u8
                };
                [whole(blue), whole(green), whole(red), alpha]
            };
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(width: u32, height: u32) -> Bitmap {
        let pixels = (0..width * height)
            .flat_map(|i| [i as u8, 0, 0, 255])
            .collect();
        Bitmap::new(width, height, 2., pixels).unwrap()
    }

    #[test]
    fn crop_keeps_the_rows_inside_the_area() {
        let part = numbered(4, 4).crop(Rect::new(1., 1., 2., 2.)).unwrap();
        assert_eq!((part.width, part.height), (2, 2));
        let reds: Vec<u8> = part
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .collect();
        assert_eq!(reds, [5, 6, 9, 10]);
    }

    #[test]
    fn crop_is_cut_to_the_image_and_refuses_what_lies_outside() {
        let part = numbered(4, 4).crop(Rect::new(-5., 2., 20., 20.)).unwrap();
        assert_eq!((part.width, part.height), (4, 2));
        assert!(numbered(4, 4).crop(Rect::new(9., 9., 2., 2.)).is_err());
        assert!(numbered(4, 4).crop(Rect::new(3.6, 0., 0.2, 2.)).is_err());
    }

    #[test]
    fn a_small_image_comes_back_out_of_the_middle_of_a_large_one() {
        let small = numbered(3, 2);
        let (whole, area) = small.in_middle_of(8, 5).unwrap();
        assert_eq!((whole.width, whole.height), (8, 5));
        assert_eq!(area, Rect::new(2., 1., 3., 2.));
        assert_eq!(whole.crop(area).unwrap().pixels, small.pixels);
        assert_eq!(whole.pixel(1, 1), Some([0; 4]));
        assert_eq!(whole.pixel(4, 3), Some([0; 4]));
        assert!(small.in_middle_of(8, 1).is_err());
    }

    #[test]
    fn turning_and_flipping_move_the_corners() {
        let image = numbered(3, 2);
        let reds = |image: &Bitmap| -> Vec<u8> {
            image
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[0])
                .collect()
        };
        let right = image.rotate(1);
        assert_eq!((right.width, right.height), (2, 3));
        assert_eq!(reds(&right), [3, 0, 4, 1, 5, 2]);
        assert_eq!(reds(&image.rotate(3)), [2, 5, 1, 4, 0, 3]);
        assert_eq!(reds(&right.rotate(3)), reds(&image));
        assert_eq!(reds(&image.flip(false)), [2, 1, 0, 5, 4, 3]);
        assert_eq!(reds(&image.flip(true)), [3, 4, 5, 0, 1, 2]);
    }

    #[test]
    fn bgra_swaps_channels_and_undoes_the_alpha() {
        let image = Bitmap::new(2, 1, 1., vec![10, 20, 30, 255, 50, 0, 25, 128]).unwrap();
        assert_eq!(image.to_bgra(), [30, 20, 10, 255, 50, 0, 100, 128]);
    }

    #[test]
    fn jpeg_keeps_the_profile_and_puts_transparent_parts_on_white() {
        let mut pixels = [40, 80, 120, 255].repeat(16 * 32);
        pixels.extend([0, 0, 0, 0].repeat(16 * 32));
        let image = Bitmap::new(32, 32, 2., pixels).unwrap();
        let image = image.with_icc(Some(vec![7; 200]));
        let back = Bitmap::decode(&image.to_jpeg(92).unwrap(), 2.).unwrap();
        assert_eq!((back.width, back.height), (32, 32));
        assert_eq!(back.icc.as_deref(), image.icc.as_deref());
        let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 6);
        assert!(near(back.pixel(4, 4).unwrap(), [40, 80, 120, 255]));
        assert!(near(back.pixel(4, 28).unwrap(), [255; 4]));
    }

    #[test]
    fn png_round_trip_keeps_pixels_and_color_profile() {
        let image = numbered(5, 3).with_icc(Some(vec![7; 200]));
        let back = Bitmap::decode(&image.to_png().unwrap(), 2.).unwrap();
        assert_eq!(back.pixels, image.pixels);
        assert_eq!(back.icc.as_deref(), image.icc.as_deref());
    }
}

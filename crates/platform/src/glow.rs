//! What is brighter than white on the screen, from the capture to a file that shows it again.

use anyhow::{Context, Result, ensure};
use half::f16;
use half::slice::HalfFloatSliceExt;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext,
    CGDataProvider, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, CGImageComponentInfo,
};
use objc2_core_image::{
    CIContext, CIImage, CIImageRepresentationOption, kCIFormatRGBA8,
    kCIImageRepresentationHDRGainMapAsRGB, kCIImageRepresentationHDRImage,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use objc2_image_io::{
    CGImageSource, kCGImageAuxiliaryDataTypeISOGainMap, kCGImageDestinationLossyCompressionQuality,
    kCGImagePropertyDPIHeight, kCGImagePropertyDPIWidth,
};
use snipeek_core::Bitmap;
use snipeek_core::glow::Glow;

use crate::capture::{cg_image, color_space, pixels};

/// Light this little above white comes from rounding.
const FAINT: f32 = 1.02;
/// Fewer pixels than this that are clearly brighter than white are no HDR picture.
const FEWEST: usize = 64;
/// What is clearly brighter than white. The strongest colors of a display come close to it in the
/// smaller color space of a capture.
const BRIGHT: f32 = 1.3;
/// How far apart the channels of two captures of the same thing can be.
const CLOSE: u8 = 3;

/// Four channels of a pixel as numbers with a point: red, green, blue and alpha.
const LAYOUT: CGBitmapInfo = CGBitmapInfo(
    CGImageAlphaInfo::PremultipliedLast.0
        | CGImageComponentInfo::Float.0
        | CGImageByteOrderInfo::Order16Little.0,
);

/// The picture of a display that shows HDR, or nothing when this one does not. `plain` is a
/// capture of the same moment without HDR, whose colors are exact.
pub(crate) fn separate(capture: &CGImage, plain: &Bitmap) -> Result<Option<Bitmap>> {
    if !is_bright(capture) {
        return Ok(None);
    }
    // White is 1 in the colors of the display, and light adds up.
    let own = color_space(plain).context("the display has no color space")?;
    let linear = own
        .extended_linearized()
        .context("no HDR for this display")?;
    let mut light = drawn(capture, &linear)?;
    let count = light.len() / 4;
    ensure!(
        count * 4 == plain.pixels.len(),
        "the captures differ in size"
    );
    let doublings: Vec<f32> = (0..=u16::MAX)
        .map(|bits| match f16::from_bits(bits).to_f32() {
            value if value > FAINT && value.is_finite() => value.log2(),
            _ => 0.,
        })
        .collect();
    let stops = light
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[red, green, blue, _]| [red, green, blue])
        .map(|value| doublings[usize::from(value.to_bits())])
        .fold(0., f32::max);
    if stops < BRIGHT.log2() {
        return Ok(None);
    }
    let mut map = Vec::with_capacity(count * 4);
    for pixel in light.as_chunks_mut::<4>().0 {
        for value in &mut pixel[..3] {
            let doublings = doublings[usize::from(value.to_bits())];
            map.push((doublings / stops * 255.).round() as u8);
            *value = value.max(f16::ZERO).min(f16::ONE);
        }
        map.push(255);
    }
    let clipped = image_of(&light, (plain.width, plain.height), &linear)?;
    let mut picture = pixels(&clipped, &own)?;
    // Both captures show the same unless something moved in between. Then the picture has to be
    // of the moment the light is of.
    let own = picture.as_chunks_mut::<4>().0.iter_mut();
    for (pixel, exact) in own.zip(plain.pixels.as_chunks::<4>().0) {
        if pixel
            .iter()
            .zip(exact)
            .all(|(a, b)| a.abs_diff(*b) <= CLOSE)
        {
            *pixel = *exact;
        }
    }
    let map = Bitmap::new(plain.width, plain.height, plain.scale, map)?;
    let picture = Bitmap::new(plain.width, plain.height, plain.scale, picture)?;
    let picture = picture.with_icc(plain.icc.as_deref().cloned());
    Ok(Some(picture.with_glow(Some(Glow::new(map, stops)?))))
}

/// The types of files that take the light along. Where it cannot be shown, they look like the
/// picture alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Heic,
    Jpeg,
}

/// Writes a picture with its light. `quality` is from 1 to 100.
pub fn encode(image: &Bitmap, kind: Kind, quality: u8) -> Result<Vec<u8>> {
    let parts = Parts::new(image, kind, quality)?;
    let file = parts.write(true)?;
    if has_light(&file) {
        return Ok(file);
    }
    // macOS 15 leaves the light out without a word when it is asked for by color.
    parts.write(false)
}

/// What a file is made from.
struct Parts {
    kind: Kind,
    picture: Retained<CIImage>,
    bright: Retained<CIImage>,
    space: CFRetained<CGColorSpace>,
    quality: f32,
}

impl Parts {
    fn new(image: &Bitmap, kind: Kind, quality: u8) -> Result<Self> {
        let image = &match kind {
            Kind::Heic => image.clone(),
            Kind::Jpeg => image.on_white(),
        };
        let glow = image.glow.as_ref().context("the picture has no light")?;
        let space = color_space(image).context("the image has no color space")?;
        let linear = space
            .extended_linearized()
            .context("no HDR for its colors")?;
        let mut light = drawn(&*cg_image(image)?, &linear)?;
        let factors = glow.factors();
        let map = glow.map.pixels.as_chunks::<4>().0;
        for (pixel, map) in light.as_chunks_mut::<4>().0.iter_mut().zip(map) {
            for (value, map) in pixel[..3].iter_mut().zip(map) {
                if *map > 0 {
                    *value = f16::from_f32(value.to_f32() * factors[usize::from(*map)]);
                }
            }
        }
        let bright = image_of(&light, (image.width, image.height), &linear)?;
        let density = Retained::<AnyObject>::from(NSNumber::new_f32(image.scale * 72.));
        // SAFETY: The keys are constants of the system, and each has the kind of value it asks for.
        unsafe {
            let sides = [kCGImagePropertyDPIWidth, kCGImagePropertyDPIHeight];
            let sides = sides.map(|key| NSString::from_str(&key.to_string()));
            let properties = NSDictionary::from_retained_objects(
                &[&*sides[0], &*sides[1]],
                &[density.clone(), density],
            );
            let picture = CIImage::imageWithCGImage(&*cg_image(image)?);
            Ok(Self {
                kind,
                picture: picture.imageBySettingProperties(properties.cast_unchecked()),
                bright: CIImage::imageWithCGImage(&bright),
                space,
                quality: f32::from(quality.clamp(1, 100)) / 100.,
            })
        }
    }

    /// Makes the file, with its light for each color or else for all of them together, which is
    /// less true to what is bright and colorful.
    fn write(&self, by_color: bool) -> Result<Vec<u8>> {
        let bright: Retained<AnyObject> = self.bright.clone().into();
        // SAFETY: The keys are constants of the system, and each has the kind of value it asks for.
        let written = unsafe {
            let share = NSString::from_str(&kCGImageDestinationLossyCompressionQuality.to_string());
            let options: Retained<NSDictionary<CIImageRepresentationOption, AnyObject>> =
                NSDictionary::from_retained_objects(
                    &[
                        kCIImageRepresentationHDRImage,
                        kCIImageRepresentationHDRGainMapAsRGB,
                        &share,
                    ],
                    &[
                        bright,
                        Retained::from(NSNumber::new_bool(by_color)),
                        Retained::from(NSNumber::new_f32(self.quality)),
                    ],
                );
            let context = CIContext::context();
            match self.kind {
                Kind::Heic => context.HEIFRepresentationOfImage_format_colorSpace_options(
                    &self.picture,
                    kCIFormatRGBA8,
                    &self.space,
                    &options,
                ),
                Kind::Jpeg => context.JPEGRepresentationOfImage_colorSpace_options(
                    &self.picture,
                    &self.space,
                    &options,
                ),
            }
        };
        Ok(written.context("the light cannot be written")?.to_vec())
    }
}

/// Whether a file has light beside its picture.
fn has_light(file: &[u8]) -> bool {
    let data = CFData::from_bytes(file);
    // SAFETY: The type is a constant of the system.
    unsafe {
        CGImageSource::with_data(&data, None).is_some_and(|source| {
            let light = source.auxiliary_data_info_at_index(0, kCGImageAuxiliaryDataTypeISOGainMap);
            light.is_some()
        })
    }
}

/// Whether anything is clearly brighter than white. Most screens have nothing of the kind, so this
/// looks at the capture as it is.
fn is_bright(capture: &CGImage) -> bool {
    let is_known = CGImage::bits_per_component(Some(capture)) == 16
        && CGImage::bitmap_info(Some(capture)).0 & !CGBitmapInfo::AlphaInfoMask.0
            == LAYOUT.0 & !CGBitmapInfo::AlphaInfoMask.0;
    let data = CGImage::data_provider(Some(capture));
    let data = data.and_then(|provider| CGDataProvider::data(Some(&provider)));
    let Some(data) = data.filter(|_| is_known) else {
        return true;
    };
    // The channels are written in the curve of sRGB.
    let least = f16::from_f32(1.055 * BRIGHT.powf(1. / 2.4) - 0.055).to_bits();
    let bright = least..f16::INFINITY.to_bits();
    let (width, row) = (
        CGImage::width(Some(capture)),
        CGImage::bytes_per_row(Some(capture)),
    );
    // SAFETY: Nobody changes the data while this reads it.
    let bytes = unsafe { data.as_bytes_unchecked() };
    let rows = bytes.chunks(row);
    let pixels = rows.flat_map(|row| row.as_chunks::<8>().0.iter().take(width));
    let is_lit = |pixel: &&[u8; 8]| {
        let channel = |at: usize| u16::from_le_bytes([pixel[at], pixel[at + 1]]);
        [0, 2, 4].iter().any(|at| bright.contains(&channel(*at)))
    };
    pixels.filter(is_lit).nth(FEWEST - 1).is_some()
}

fn whole(image: &CGImage) -> CGRect {
    let (width, height) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    CGRect::new(
        CGPoint::new(0., 0.),
        CGSize::new(width as f64, height as f64),
    )
}

/// The channels of an image in another color space, beyond white where it is.
fn drawn(image: &CGImage, space: &CGColorSpace) -> Result<Vec<f16>> {
    let (width, height) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    let mut pixels = vec![f16::ZERO; width * height * 4];
    // SAFETY: The buffer holds `height` rows of `width * 8` bytes and outlives the context.
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            width,
            height,
            16,
            width * 8,
            Some(space),
            LAYOUT.0,
        )
    }
    .context("the light cannot be drawn")?;
    CGContext::draw_image(Some(&context), whole(image), Some(image));
    drop(context);
    Ok(pixels)
}

fn image_of(
    pixels: &[f16],
    (width, height): (u32, u32),
    space: &CGColorSpace,
) -> Result<CFRetained<CGImage>> {
    let bits = pixels.reinterpret_cast();
    // SAFETY: Any two bytes are a number, and there are as many as the slice has.
    let bytes = unsafe { std::slice::from_raw_parts(bits.as_ptr().cast(), bits.len() * 2) };
    let data = CFData::from_bytes(bytes);
    let provider = CGDataProvider::with_cf_data(Some(&data)).context("the image is empty")?;
    // SAFETY: The provider holds as many bytes as the sizes say.
    unsafe {
        CGImage::new(
            width as usize,
            height as usize,
            16,
            64,
            width as usize * 8,
            Some(space),
            LAYOUT,
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .context("the light cannot be handed to the system")
}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::{CFDictionary, CFString};
    use objc2_core_graphics::{kCGColorSpaceDisplayP3, kCGColorSpaceExtendedDisplayP3};
    use objc2_image_io::{kCGImageSourceDecodeRequest, kCGImageSourceDecodeToHDR};

    use super::*;

    const SIZE: (u32, u32) = (320, 64);
    /// How bright the ten stripes of the screen are, where 1 is white.
    const STRIPES: [[f32; 3]; 10] = [
        [0.2, 0.2, 0.2],
        [0.5, 0.5, 0.5],
        [1., 1., 1.],
        [1.5, 1.5, 1.5],
        [2., 2., 2.],
        [3., 3., 3.],
        [4., 2., 1.],
        [4., 0.2, 0.1],
        [0.1, 0.3, 3.],
        [8., 8., 8.],
    ];

    fn curve(light: f32) -> f32 {
        match light {
            light if light <= 0.0031308 => light * 12.92,
            light => 1.055 * light.powf(1. / 2.4) - 0.055,
        }
    }

    fn space(name: &CFString) -> CFRetained<CGColorSpace> {
        CGColorSpace::with_name(Some(name)).unwrap()
    }

    /// What the system hands over for a screen with stripes, with HDR and without.
    fn captures(brightest: f32) -> (CFRetained<CGImage>, Bitmap) {
        // SAFETY: These are constants of the system.
        let (extended, plain) = unsafe {
            (
                space(kCGColorSpaceExtendedDisplayP3),
                space(kCGColorSpaceDisplayP3),
            )
        };
        let stripes = (0..SIZE.0 * SIZE.1).map(|at| {
            let stripe = STRIPES[(at % SIZE.0 / 32) as usize];
            stripe.map(|light| curve(light.min(brightest)))
        });
        let bright: Vec<f16> = stripes
            .clone()
            .flat_map(|[red, green, blue]| [red, green, blue, 1.].map(f16::from_f32))
            .collect();
        let pixels = stripes.flat_map(|[red, green, blue]| {
            [red, green, blue, 1.].map(|value| (value.min(1.) * 255.).round() as u8)
        });
        let picture = Bitmap::new(SIZE.0, SIZE.1, 2., pixels.collect()).unwrap();
        let icc = CGColorSpace::icc_data(Some(&plain)).map(|data| data.to_vec());
        let bright = image_of(&bright, SIZE, &extended).unwrap();
        (bright, picture.with_icc(icc))
    }

    /// How bright the middle of each stripe is in a file.
    fn read(file: &[u8], with_light: bool) -> Vec<[f32; 3]> {
        let data = CFData::from_bytes(file);
        // SAFETY: The options are constants of the system.
        let image = unsafe {
            let options = CFDictionary::<CFString, CFString>::from_slices(
                &[kCGImageSourceDecodeRequest],
                &[kCGImageSourceDecodeToHDR],
            );
            let options = with_light.then_some(options.as_opaque());
            let source = CGImageSource::with_data(&data, None).unwrap();
            source.image_at_index(0, options).unwrap()
        };
        assert_eq!(CGImage::width(Some(&image)), SIZE.0 as usize);
        // SAFETY: This is a constant of the system.
        let linear = unsafe { space(kCGColorSpaceDisplayP3) };
        let light = drawn(&image, &linear.extended_linearized().unwrap()).unwrap();
        let middle = SIZE.0 as usize * SIZE.1 as usize / 2;
        (0..10)
            .map(|stripe| {
                let at = (middle + stripe * 32 + 16) * 4;
                [0, 1, 2].map(|channel| light[at + channel].to_f32())
            })
            .collect()
    }

    #[test]
    fn light_above_white_is_told_from_the_picture() {
        let (bright, plain) = captures(8.);
        let picture = separate(&bright, &plain).unwrap().unwrap();
        assert_eq!(picture.pixels, plain.pixels);
        let glow = picture.glow.unwrap();
        assert!((glow.stops - 3.).abs() < 0.01, "{}", glow.stops);
        let factors = glow.factors();
        for (index, stripe) in STRIPES.iter().enumerate() {
            let map = glow.map.pixel(index as u32 * 32 + 16, 30).unwrap();
            for (map, light) in map.iter().zip(stripe) {
                let factor = factors[usize::from(*map)];
                assert!((factor / light.max(1.) - 1.).abs() < 0.01, "{stripe:?}");
            }
        }
    }

    #[test]
    fn a_screen_without_hdr_has_no_light() {
        let (bright, plain) = captures(1.);
        assert!(separate(&bright, &plain).unwrap().is_none());
        let (bright, plain) = captures(1.1);
        assert!(separate(&bright, &plain).unwrap().is_none());
    }

    #[test]
    fn what_moved_is_taken_from_the_moment_of_the_light() {
        let (bright, plain) = captures(8.);
        let mut pixels = plain.pixels.to_vec();
        // The bright stripe was dark a moment before, and one gray is a little off.
        for row in pixels.chunks_mut(SIZE.0 as usize * 4) {
            row[9 * 32 * 4..].fill(0);
            row[..32 * 4]
                .iter_mut()
                .step_by(4)
                .for_each(|red| *red += 1);
        }
        let earlier = Bitmap::new(SIZE.0, SIZE.1, 2., pixels).unwrap();
        let earlier = earlier.with_icc(plain.icc.as_deref().cloned());
        let picture = separate(&bright, &earlier).unwrap().unwrap();
        assert_eq!(picture.pixel(310, 30), Some([255; 4]));
        assert_eq!(picture.pixel(5, 30), earlier.pixel(5, 30));
    }

    #[test]
    fn files_look_like_the_picture_and_shine_where_that_can_be_shown() {
        let (bright, plain) = captures(8.);
        let picture = separate(&bright, &plain).unwrap().unwrap();
        for kind in [Kind::Heic, Kind::Jpeg] {
            // Not every system can keep the light of each color.
            let by_color = Parts::new(&picture, kind, 95).unwrap().write(true).unwrap();
            check(&encode(&picture, kind, 95).unwrap(), has_light(&by_color));
            let together = Parts::new(&picture, kind, 95).unwrap().write(false);
            check(&together.unwrap(), false);
        }
    }

    /// Compares a file with the stripes. Colors are only known to be right if it has the light of
    /// each of them.
    fn check(file: &[u8], by_color: bool) {
        assert!(has_light(file));
        let (alone, whole) = (read(file, false), read(file, true));
        println!(
            "{} bytes, by color {by_color}: {alone:.2?} {whole:.2?}",
            file.len()
        );
        for ((alone, whole), stripe) in alone.iter().zip(&whole).zip(STRIPES) {
            let is_gray = stripe[0] == stripe[1] && stripe[1] == stripe[2];
            for ((alone, whole), light) in alone.iter().zip(whole).zip(stripe) {
                assert!((alone - light.min(1.)).abs() < 0.04, "{alone} for {light}");
                let off = (whole - light).abs();
                let is_right = off < 0.04 + light * 0.06;
                assert!(is_right || !(is_gray || by_color), "{whole} for {light}");
            }
            let most = |colors: &[f32; 3]| colors.iter().copied().fold(0., f32::max);
            assert!(
                most(&stripe) <= 1. || most(whole) > most(alone) * 1.2,
                "{stripe:?}"
            );
        }
    }
}

//! Turning the colors of a display into the sRGB values designs are written in.

use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGColor, CGColorRenderingIntent, CGColorSpace, kCGColorSpaceSRGB};
use snipeek_core::Bitmap;
use snipeek_core::color::Rgb;

pub struct ToSrgb {
    from: Option<CFRetained<CGColorSpace>>,
    srgb: Option<CFRetained<CGColorSpace>>,
}

impl ToSrgb {
    pub fn new(image: &Bitmap) -> Self {
        Self {
            from: crate::capture::color_space(image),
            // SAFETY: The name is a constant of the system.
            srgb: unsafe { CGColorSpace::with_name(Some(kCGColorSpaceSRGB)) },
        }
    }

    /// Colors sRGB cannot show are cut to the nearest one it can.
    pub fn convert(&self, pixel: [u8; 4]) -> Rgb {
        let plain = [pixel[0], pixel[1], pixel[2]];
        self.matched(plain).unwrap_or(plain)
    }

    fn matched(&self, color: Rgb) -> Option<Rgb> {
        let [red, green, blue] = color.map(|channel| f64::from(channel) / 255.);
        let parts = [red, green, blue, 1.];
        // SAFETY: Both color spaces are RGB, which takes three parts and alpha.
        unsafe {
            let color = CGColor::new(self.from.as_deref(), parts.as_ptr())?;
            let color = CGColor::new_copy_by_matching_to_color_space(
                self.srgb.as_deref(),
                CGColorRenderingIntent::RenderingIntentRelativeColorimetric,
                Some(&color),
                None,
            )?;
            if CGColor::number_of_components(Some(&color)) < 3 {
                return None;
            }
            let parts = std::slice::from_raw_parts(CGColor::components(Some(&color)), 3);
            Some(std::array::from_fn(|i| {
                (parts[i].clamp(0., 1.) * 255.).round() as u8
            }))
        }
    }
}

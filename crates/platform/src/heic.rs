//! Images in the format photos have on Apple's devices, which only the system can write.

use anyhow::{Context, Result, ensure};
use objc2_core_foundation::{CFDictionary, CFMutableData, CFNumber, CFString};
use objc2_image_io::{
    CGImageDestination, kCGImageDestinationLossyCompressionQuality, kCGImagePropertyDPIHeight,
    kCGImagePropertyDPIWidth,
};
use snipeek_core::Bitmap;

use crate::capture::cg_image;

/// `quality` is from 1 to 100.
pub fn encode(image: &Bitmap, quality: u8) -> Result<Vec<u8>> {
    let picture = cg_image(image)?;
    let data = CFMutableData::new(None, 0).context("there is no memory for the image")?;
    let kind = CFString::from_static_str("public.heic");
    let share = CFNumber::new_f64(f64::from(quality.clamp(1, 100)) / 100.);
    let density = CFNumber::new_f64(f64::from(image.scale) * 72.);
    // SAFETY: The keys are constants of the system, and each has the kind of value it asks for.
    let written = unsafe {
        let properties = CFDictionary::<CFString, CFNumber>::from_slices(
            &[
                kCGImageDestinationLossyCompressionQuality,
                kCGImagePropertyDPIWidth,
                kCGImagePropertyDPIHeight,
            ],
            &[&*share, &*density, &*density],
        );
        let target = CGImageDestination::with_data(&data, &kind, 1, None)
            .context("this Mac cannot write HEIC")?;
        target.add_image(&picture, Some(properties.as_opaque()));
        target.finalize()
    };
    ensure!(written, "the image cannot be written as HEIC");
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_becomes_a_heic_file_that_is_smaller_with_less_quality() {
        let pixels = (0..128u32 * 96).flat_map(|at| {
            let (x, y) = (at % 128, at / 128);
            [(x * 2) as u8, (y * 2) as u8, ((x * y) % 251) as u8, 255]
        });
        let image = Bitmap::new(128, 96, 2., pixels.collect()).unwrap();
        let [fine, coarse] = [95, 20].map(|quality| encode(&image, quality).unwrap());
        assert_eq!(&fine[4..8], b"ftyp");
        assert!(coarse.len() < fine.len());
    }
}

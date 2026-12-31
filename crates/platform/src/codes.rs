//! Finding QR codes in images with Vision, on this Mac only.

use anyhow::{Result, anyhow};
use objc2::AnyThread;
use objc2_foundation::{NSArray, NSDictionary};
use objc2_vision::{
    VNBarcodeSymbologyMicroQR, VNBarcodeSymbologyQR, VNDetectBarcodesRequest,
    VNImageRequestHandler, VNRequest,
};
use snipeek_core::{Bitmap, Rect};

use crate::capture::cg_image;
use crate::ocr::in_pixels;

/// A code, what it says and where it is in the image.
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub text: String,
    pub rect: Rect,
}

/// Lets the system load what it needs to find codes, which takes up to two seconds the first time
/// an app asks for it.
pub fn prepare() -> Result<()> {
    find(&Bitmap::new(64, 64, 2., vec![255; 64 * 64 * 4])?).map(|_| ())
}

/// The codes in an image, in the order in which one reads. Takes a few hundredths of a second for a
/// full screen.
pub fn find(image: &Bitmap) -> Result<Vec<Code>> {
    let picture = cg_image(image)?;
    let mut codes: Vec<Code> = unsafe {
        let request = VNDetectBarcodesRequest::new();
        let kinds: Vec<_> = [VNBarcodeSymbologyQR, VNBarcodeSymbologyMicroQR]
            .into_iter()
            .flatten()
            .collect();
        request.setSymbologies(&NSArray::from_slice(&kinds));
        let handler = VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            &picture,
            &NSDictionary::new(),
        );
        let requests: [&VNRequest; 1] = [&request];
        handler
            .performRequests_error(&NSArray::from_slice(&requests))
            .map_err(|error| anyhow!("{}", error.localizedDescription()))?;
        let found = request.results();
        found
            .iter()
            .flat_map(|results| results.iter())
            .filter_map(|code| {
                Some(Code {
                    text: code.payloadStringValue()?.to_string(),
                    rect: in_pixels(code.boundingBox(), image),
                })
            })
            .filter(|code| !code.text.trim().is_empty())
            .collect()
    };
    // Codes that stand side by side are never quite as high as each other.
    let row = |code: &Code| code.rect.y + code.rect.height / 2.;
    codes.sort_by(|a, b| {
        let is_beside = (row(a) - row(b)).abs() < a.rect.height.min(b.rect.height) / 2.;
        match is_beside {
            true => a.rect.x.total_cmp(&b.rect.x),
            false => row(a).total_cmp(&row(b)),
        }
    });
    Ok(codes)
}

//! Images, files and text on the clipboard.

use std::path::PathBuf;
use std::sync::OnceLock;

use anyhow::{Context, Result, ensure};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardTypeFileURL,
    NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString, NSURL};
use snipeek_core::Bitmap;

pub enum Content {
    Image(Bitmap),
    Files(Vec<PathBuf>),
    Text(String),
}

static OWN: OnceLock<String> = OnceLock::new();

/// Leaves the clipboard of the system alone from now on and uses one of that name, for trials.
pub fn use_own(name: &str) {
    let _ = OWN.set(name.to_owned());
}

fn board() -> Retained<NSPasteboard> {
    match OWN.get() {
        Some(name) => NSPasteboard::pasteboardWithName(&NSString::from_str(name)),
        None => NSPasteboard::generalPasteboard(),
    }
}

/// Takes the image as a PNG file, which is best made off the main thread.
pub fn copy_png(png: &[u8]) -> Result<()> {
    put_png(&board(), png)
}

fn put_png(board: &NSPasteboard, png: &[u8]) -> Result<()> {
    let png = NSData::with_bytes(png);
    board.clearContents();
    // Apps that ask for TIFF get it made from the PNG by the system.
    let done = unsafe { board.setData_forType(Some(&png), NSPasteboardTypePNG) };
    ensure!(done, "the clipboard did not take the image");
    Ok(())
}

pub fn copy_text(text: &str) -> Result<()> {
    let board = board();
    board.clearContents();
    let done =
        unsafe { board.setString_forType(&NSString::from_str(text), NSPasteboardTypeString) };
    ensure!(done, "the clipboard did not take the text");
    Ok(())
}

pub fn copy_file(path: &std::path::Path) -> Result<()> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let board = board();
    board.clearContents();
    let text = url.absoluteString().context("the file has no address")?;
    let done = unsafe { board.setString_forType(&text, NSPasteboardTypeFileURL) };
    ensure!(done, "the clipboard did not take the file");
    Ok(())
}

/// What is on the clipboard, files before the icons that come along with them.
pub fn read() -> Option<Content> {
    take(&board())
}

fn take(board: &NSPasteboard) -> Option<Content> {
    let files: Vec<PathBuf> = board
        .pasteboardItems()
        .iter()
        .flat_map(|items| items.iter())
        .filter_map(|item| {
            let text = unsafe { item.stringForType(NSPasteboardTypeFileURL) }?;
            Some(PathBuf::from(
                NSURL::URLWithString(&text)?.path()?.to_string(),
            ))
        })
        .collect();
    if !files.is_empty() {
        return Some(Content::Files(files));
    }
    let types = unsafe { NSArray::from_slice(&[NSPasteboardTypePNG, NSPasteboardTypeTIFF]) };
    if let Some(kind) = board.availableTypeFromArray(&types)
        && let Some(data) = board.dataForType(&kind)
        && let Ok(image) = decode(&data)
    {
        return Some(Content::Image(image));
    }
    let text = unsafe { board.stringForType(NSPasteboardTypeString) }?.to_string();
    (!text.trim().is_empty()).then_some(Content::Text(text))
}

/// Reads an image file of any kind the system knows.
pub fn read_image(path: &std::path::Path) -> Result<Bitmap> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    decode(&NSData::with_bytes(&bytes))
}

fn decode(data: &NSData) -> Result<Bitmap> {
    let image: Retained<NSBitmapImageRep> =
        NSBitmapImageRep::imageRepWithData(data).context("not an image")?;
    // The size in points against the size in pixels tells how dense the image is.
    let (pixels, points) = (image.pixelsWide() as f64, image.size().width);
    let scale = if points > 0. {
        (pixels / points).clamp(1., 4.) as f32
    } else {
        1.
    };
    let png = unsafe {
        image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    Bitmap::decode(&png.context("the image cannot be read")?.to_vec(), scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses a clipboard of its own, so the one in use keeps what it holds.
    #[test]
    fn an_image_comes_back_with_its_pixels_and_density() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let pixels = (0..40 * 30u32)
            .flat_map(|i| [i as u8, 90, 200, 255])
            .collect();
        let image = Bitmap::new(40, 30, 2., pixels).unwrap();
        put_png(&board, &image.to_png().unwrap()).unwrap();
        let Some(Content::Image(back)) = take(&board) else {
            panic!("no image came back")
        };
        assert_eq!((back.width, back.height, back.scale), (40, 30, 2.));
        let off = back
            .pixels
            .iter()
            .zip(&*image.pixels)
            .map(|(a, b)| a.abs_diff(*b))
            .max();
        assert!(off.unwrap() <= 2, "colors are off by {off:?}");
        let _: () = unsafe { objc2::msg_send![&*board, releaseGlobally] };
    }
}

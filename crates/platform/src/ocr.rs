//! Reading text in images with Vision, on this Mac only.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use objc2::AnyThread;
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSArray, NSDictionary, NSRange, NSString};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};
use snipeek_core::annotation::{Annotation, Shape, Style};
use snipeek_core::ocr::{TextLine, Unit, join, split_units, tiles};
use snipeek_core::text::Font;
use snipeek_core::{Bitmap, Point, Rect, render};

use crate::capture::cg_image;

const LANGUAGES: [&str; 5] = ["zh-Hans", "zh-Hant", "en-US", "ja-JP", "ko-KR"];

/// Lets the system get ready to recognize text. It has a model for each of several kinds of text
/// and takes up to 15 seconds for each the first time an app needs it, later next to none.
/// Returns how long each took.
pub fn prepare() -> Result<Vec<Duration>> {
    const TEXTS: [&str; 4] = [
        "打开设置 Settings 2026 ",
        "The quick brown fox 45 ",
        "检查快捷键是否被其他应用占用，",
        "let url = \"https://example.com/a?b=1\"; // 注释 ",
    ];
    let mut times = Vec::new();
    for text in TEXTS {
        for (width, height, size) in [
            (1800, 1200, 18.),
            (1800, 1200, 20.),
            (1800, 1200, 28.),
            (1800, 1200, 48.),
            (900, 90, 26.),
            (320, 1200, 24.),
        ] {
            let picture = sample(width, height, size, text)?;
            let start = Instant::now();
            read(&picture)?;
            times.push(start.elapsed());
        }
    }
    Ok(times)
}

/// A picture full of text.
fn sample(width: u32, height: u32, size: f32, text: &str) -> Result<Bitmap> {
    let paper = vec![255; (width * height * 4) as usize];
    let style = Style {
        color: [20, 20, 20, 255],
        width: 2.,
        filled: false,
        ..Style::default()
    };
    let rows = (height as f32 / (size * 2.)) as u32;
    let marks: Vec<Annotation> = (0..rows)
        .map(|row| Annotation {
            id: row.into(),
            shape: Shape::Text {
                at: Point::new(20., 10. + row as f32 * size * 2.),
                // Short and long lines.
                text: text.repeat((row % 4 + 1) as usize),
                size,
                background: false,
                font: Font::default(),
            },
            style,
        })
        .collect();
    render::flatten(&Bitmap::new(width, height, 2., paper)?, &marks)
}

/// Recognizes the text of an image. Takes a second for a full screen: call it off the main thread.
pub fn recognize(image: &Bitmap) -> Result<Vec<TextLine>> {
    let tiles = tiles(image.width as f32, image.height as f32);
    // Several at once take little longer than one.
    let next = AtomicUsize::new(0);
    let readers = tiles.len().min(4);
    let found: Vec<Result<Vec<_>>> = std::thread::scope(|scope| {
        let work = || {
            let mut parts = Vec::new();
            while let Some((area, core)) = tiles.get(next.fetch_add(1, Ordering::Relaxed)) {
                parts.push((*core, read_part(image, *area)?));
            }
            Ok(parts)
        };
        let readers: Vec<_> = (0..readers).map(|_| scope.spawn(work)).collect();
        let crashed = |_| Err(anyhow!("the recognition of text has crashed"));
        readers
            .into_iter()
            .map(|reader| reader.join().unwrap_or_else(crashed))
            .collect()
    });
    let mut parts = Vec::with_capacity(tiles.len());
    for some in found {
        parts.extend(some?);
    }
    // Lines are put together from left to right.
    parts.sort_by(|(a, _), (b, _)| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    Ok(join(parts))
}

fn read_part(image: &Bitmap, area: Rect) -> Result<Vec<TextLine>> {
    let part = image.crop(area)?;
    let mut lines = read(&part)?;
    // For a few sizes of a picture full of text the system finds none, without an error. Other
    // sizes of the same picture are fine, so it is read once more in two halves.
    if lines.is_empty() && part.height > 200 && has_detail(&part) {
        let (width, height) = (part.width as f32, part.height as f32);
        let half = (height / 2.).round();
        let halves = [
            (0., half, Rect::new(0., 0., width, half + SHARED)),
            (
                half,
                height - half,
                Rect::new(0., half - SHARED, width, height - half + SHARED),
            ),
        ];
        let mut found = Vec::new();
        for (y, height, area) in halves {
            let mut lines = read(&part.crop(area)?)?;
            shift(&mut lines, area.x, area.y);
            found.push((Rect::new(0., y, width, height), lines));
        }
        lines = join(found);
    }
    shift(&mut lines, area.x, area.y);
    Ok(lines)
}

/// How far the halves of a picture reach over each other.
const SHARED: f32 = 60.;

fn shift(lines: &mut [TextLine], x: f32, y: f32) {
    for line in lines {
        line.rect = line.rect.translate(x, y);
        for unit in &mut line.units {
            unit.rect = unit.rect.translate(x, y);
        }
    }
}

/// Whether there is more in a picture than plain areas: enough edges for a few letters.
fn has_detail(image: &Bitmap) -> bool {
    let row = image.width as usize * 4;
    let edges = image.pixels.chunks_exact(row).step_by(3).flat_map(|row| {
        let pixels = row.as_chunks::<4>().0;
        pixels
            .iter()
            .zip(&pixels[1..])
            .filter(|(a, b)| a[1].abs_diff(b[1]) > 40)
    });
    edges.take(60).count() == 60
}

fn read(image: &Bitmap) -> Result<Vec<TextLine>> {
    let picture = cg_image(image)?;
    unsafe {
        let request = VNRecognizeTextRequest::new();
        let languages = LANGUAGES.map(NSString::from_str);
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&languages));
        request.setAutomaticallyDetectsLanguage(true);
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(true);
        let handler = VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            &picture,
            &NSDictionary::new(),
        );
        let requests: [&VNRequest; 1] = [&request];
        handler
            .performRequests_error(&NSArray::from_slice(&requests))
            .map_err(|error| anyhow!("{}", error.localizedDescription()))?;
        let mut lines = Vec::new();
        for found in request.results().iter().flat_map(|results| results.iter()) {
            let Some(best) = found.topCandidates(1).firstObject() else {
                continue;
            };
            let text = best.string().to_string();
            let units = split_units(&text)
                .into_iter()
                .filter_map(|(start, end)| {
                    // Vision counts in UTF-16.
                    let before = text[..start].encode_utf16().count();
                    let length = text[start..end].encode_utf16().count();
                    let place = best
                        .boundingBoxForRange_error(NSRange::new(before, length))
                        .ok()?;
                    Some(Unit {
                        start,
                        end,
                        rect: in_pixels(place.boundingBox(), image),
                    })
                })
                .collect();
            lines.push(TextLine {
                text,
                rect: in_pixels(found.boundingBox(), image),
                units,
            });
        }
        Ok(lines)
    }
}

/// Vision measures in shares of the image, from its bottom left corner.
pub(crate) fn in_pixels(area: CGRect, image: &Bitmap) -> Rect {
    let (width, height) = (image.width as f32, image.height as f32);
    Rect::new(
        area.origin.x as f32 * width,
        (1. - (area.origin.y + area.size.height) as f32) * height,
        area.size.width as f32 * width,
        area.size.height as f32 * height,
    )
}

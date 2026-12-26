//! What is done with videos that are there already: looking at them, cutting them, turning them into
//! GIFs.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2_av_foundation::{
    AVAsset, AVAssetExportPresetPassthrough, AVAssetExportSession, AVAssetExportSessionStatus,
    AVAssetImageGenerator, AVFileTypeMPEG4, AVMutableComposition,
};
use objc2_core_foundation::CGSize;
use objc2_core_media::{CMTime, CMTimeRange, kCMTimeZero};
use objc2_foundation::{NSError, NSString, NSURL};
use snipeek_core::Bitmap;

use crate::capture::bitmap;

/// Long enough to copy hours of video.
const TIMEOUT: Duration = Duration::from_secs(300);
/// The steps in which times are counted. It divides by all common frame rates.
const STEPS: i32 = 600;

fn url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

fn reason(error: Retained<NSError>) -> anyhow::Error {
    anyhow!("{}", error.localizedDescription())
}

/// A video of which single pictures are wanted.
pub struct Film {
    asset: Retained<AVAsset>,
    generator: Retained<AVAssetImageGenerator>,
}

// SAFETY: Both may be used from any thread, and only one at a time has the film.
unsafe impl Send for Film {}

impl Film {
    /// Pictures are made to fit into `most`, where 0 leaves a side open. Those that need not be
    /// `exact` come much faster, but may be of a moment nearby.
    pub fn open(video: &Path, most: (u32, u32), exact: bool) -> Result<Self> {
        unsafe {
            let asset = AVAsset::assetWithURL(&url(video));
            let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
            generator.setAppliesPreferredTrackTransform(true);
            generator.setMaximumSize(CGSize::new(f64::from(most.0), f64::from(most.1)));
            if exact {
                generator.setRequestedTimeToleranceBefore(kCMTimeZero);
                generator.setRequestedTimeToleranceAfter(kCMTimeZero);
            }
            let film = Self { asset, generator };
            let seconds = film.seconds();
            ensure!(seconds.is_finite() && seconds > 0., "the video is empty");
            Ok(film)
        }
    }

    pub fn seconds(&self) -> f64 {
        unsafe { self.asset.duration().seconds() }
    }

    pub fn picture(&self, seconds: f64) -> Result<Bitmap> {
        self.picture_at(unsafe { CMTime::with_seconds(seconds, STEPS) })
    }

    fn picture_at(&self, time: CMTime) -> Result<Bitmap> {
        #[expect(
            deprecated,
            reason = "pictures are wanted one after another, off the main thread"
        )]
        let picture = unsafe {
            self.generator
                .copyCGImageAtTime_actualTime_error(time, std::ptr::null_mut())
        };
        bitmap(&*picture.map_err(reason)?, 1.)
    }
}

/// Puts videos of the same kind one after another, exactly as they are.
pub fn join(videos: &[PathBuf], target: &Path) -> Result<()> {
    unsafe {
        let whole = AVMutableComposition::composition();
        for video in videos {
            let asset = AVAsset::assetWithURL(&url(video));
            let range = CMTimeRange::new(kCMTimeZero, asset.duration());
            #[expect(deprecated, reason = "this runs off the main thread and may wait")]
            whole
                .insertTimeRange_ofAsset_atTime_error(range, &asset, whole.duration())
                .map_err(reason)?;
        }
        export(&whole, None, target)
    }
}

/// Copies the part of a video between two times, exactly as it is.
pub fn cut(video: &Path, (from, to): (f64, f64), target: &Path) -> Result<()> {
    ensure!(to > from, "there is nothing left of the video");
    unsafe {
        let asset = AVAsset::assetWithURL(&url(video));
        let range = CMTimeRange::new(
            CMTime::with_seconds(from, STEPS),
            CMTime::with_seconds(to - from, STEPS),
        );
        export(&asset, Some(range), target)
    }
}

unsafe fn export(asset: &AVAsset, range: Option<CMTimeRange>, target: &Path) -> Result<()> {
    unsafe {
        let session = AVAssetExportSession::exportSessionWithAsset_presetName(
            asset,
            AVAssetExportPresetPassthrough,
        )
        .context("the video cannot be copied")?;
        session.setOutputURL(Some(&url(target)));
        session.setOutputFileType(AVFileTypeMPEG4);
        if let Some(range) = range {
            session.setTimeRange(range);
        }
        let (sender, done) = mpsc::channel();
        let handler = RcBlock::new(move || {
            let _ = sender.send(());
        });
        #[allow(deprecated)]
        session.exportAsynchronouslyWithCompletionHandler(&handler);
        done.recv_timeout(TIMEOUT)
            .context("the video took too long")?;
        #[allow(deprecated)]
        let (status, error) = (session.status(), session.error());
        if status != AVAssetExportSessionStatus::Completed {
            return Err(error.map_or_else(|| anyhow!("the video was not written"), reason));
        }
        Ok(())
    }
}

/// Turns a video into a GIF no wider than `max_width`. Reports how far it is, from 0 to 1.
pub fn to_gif(
    video: &Path,
    gif: &Path,
    frames_per_second: u16,
    max_width: u32,
    mut progress: impl FnMut(f32),
) -> Result<()> {
    let film = Film::open(video, (max_width, 0), true)?;
    let frames = (film.seconds() * f64::from(frames_per_second)).floor() as u32;
    ensure!(frames > 0, "the video is empty");
    let mut encoder: Option<gif::Encoder<BufWriter<File>>> = None;
    // A picture that stays the same is stored once and shown for longer.
    let mut waiting: Option<(Vec<u8>, u16, u16, u16)> = None;
    let mut clock = 0u32;
    for index in 0..frames {
        let time = unsafe { CMTime::new(i64::from(index), i32::from(frames_per_second)) };
        let picture = film.picture_at(time)?;
        // GIFs count in hundredths of a second, so the rounding is spread out.
        let next = (index + 1) * 100 / u32::from(frames_per_second);
        let delay = (next - clock) as u16;
        clock = next;
        match &mut waiting {
            Some((pixels, _, _, shown)) if *pixels == *picture.pixels => *shown += delay,
            _ => {
                let size = (picture.width as u16, picture.height as u16);
                if encoder.is_none() {
                    let file = BufWriter::new(File::create(gif)?);
                    let mut new = gif::Encoder::new(file, size.0, size.1, &[])?;
                    new.set_repeat(gif::Repeat::Infinite)?;
                    encoder = Some(new);
                }
                let previous = waiting.replace((picture.pixels.to_vec(), size.0, size.1, delay));
                write(&mut encoder, previous)?;
            }
        }
        progress((index + 1) as f32 / frames as f32);
    }
    write(&mut encoder, waiting)
}

fn write(
    encoder: &mut Option<gif::Encoder<BufWriter<File>>>,
    frame: Option<(Vec<u8>, u16, u16, u16)>,
) -> Result<()> {
    if let (Some(encoder), Some((mut pixels, width, height, delay))) = (encoder, frame) {
        let mut frame = gif::Frame::from_rgba_speed(width, height, &mut pixels, 10);
        frame.delay = delay;
        encoder.write_frame(&frame)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds in which a white bar goes from left to right over black.
    const CLIP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/clip.mp4");

    /// How far to the right the bar is, from 0 to 1.
    fn bar(film: &Film, seconds: f64) -> f32 {
        let picture = film.picture(seconds).unwrap();
        let row = &picture.pixels[..picture.width as usize * 4];
        let bright: Vec<usize> = row
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, pixel)| pixel[1] > 128)
            .map(|(column, _)| column)
            .collect();
        assert!(!bright.is_empty(), "there is no bar at {seconds}");
        bright.iter().sum::<usize>() as f32 / bright.len() as f32 / picture.width as f32
    }

    #[test]
    fn videos_are_cut_and_put_together_without_losing_their_place() {
        let folder = std::env::temp_dir().join(format!("snipeek-video-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let clip = PathBuf::from(CLIP);
        let film = Film::open(&clip, (0, 0), true).unwrap();
        assert!((film.seconds() - 2.).abs() < 0.05);
        assert!((bar(&film, 1.) - 0.5).abs() < 0.05);

        // It starts in between two pictures that are stored whole.
        let part = folder.join("part.mp4");
        cut(&clip, (0.7, 1.5), &part).unwrap();
        let film = Film::open(&part, (0, 0), true).unwrap();
        assert!((film.seconds() - 0.8).abs() < 0.05, "{}", film.seconds());
        assert!((bar(&film, 0.02) - 0.36).abs() < 0.05);
        assert!(cut(&clip, (1., 1.), &folder.join("none.mp4")).is_err());

        let whole = folder.join("whole.mp4");
        join(&[clip.clone(), part, clip], &whole).unwrap();
        let film = Film::open(&whole, (0, 0), true).unwrap();
        assert!((film.seconds() - 4.8).abs() < 0.1, "{}", film.seconds());
        assert!((bar(&film, 1.) - 0.5).abs() < 0.05);
        assert!((bar(&film, 2.1) - 0.4).abs() < 0.05);
        assert!((bar(&film, 3.8) - 0.5).abs() < 0.05);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_gif_is_as_long_as_its_video() {
        let gif = std::env::temp_dir().join(format!("snipeek-{}.gif", std::process::id()));
        let mut last = 0.;
        to_gif(Path::new(CLIP), &gif, 10, 80, |done| last = done).unwrap();
        assert_eq!(last, 1.);
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options.read_info(File::open(&gif).unwrap()).unwrap();
        assert_eq!(decoder.width(), 80);
        let mut shown = 0;
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            shown += u32::from(frame.delay);
        }
        assert_eq!(shown, 200);
        std::fs::remove_file(&gif).unwrap();
    }
}

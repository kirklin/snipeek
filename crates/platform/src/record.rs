//! Recording a part of the screen to a video.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{AVFileTypeMPEG4, AVVideoCodecTypeH264};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_media::CMTime;
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_screen_capture_kit::{
    SCContentFilter, SCRecordingOutput, SCRecordingOutputConfiguration, SCRecordingOutputDelegate,
    SCStream, SCStreamConfiguration,
};
use snipeek_core::Rect;

use crate::capture::{describe, shareable_content};
use crate::video;

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct Options {
    pub display_id: u32,
    /// The part to record, in points from the top left of the display.
    pub area: Rect,
    /// Windows to leave out, such as the controls of the recording itself.
    pub hidden_windows: Vec<u32>,
    pub frames_per_second: i32,
    /// Records every pixel of the display rather than one for each point.
    pub sharp: bool,
    pub system_audio: bool,
    pub microphone: bool,
    pub show_cursor: bool,
    pub show_clicks: bool,
    pub path: PathBuf,
}

/// A recording that can rest. What comes after a rest is a take of its own, and all of them become
/// one video in the end.
pub struct Recording {
    options: Options,
    /// The takes that are complete, the first of them where the whole video will be.
    done: Vec<PathBuf>,
    /// How long those are together, in seconds.
    before: f64,
    running: Option<Take>,
}

struct Take {
    stream: Retained<SCStream>,
    output: Retained<SCRecordingOutput>,
    _watcher: Retained<Watcher>,
    finished: Receiver<std::result::Result<(), String>>,
    path: PathBuf,
}

// SAFETY: Streams may be used from any thread, and only one at a time has the recording.
unsafe impl Send for Take {}

struct Report(Sender<std::result::Result<(), String>>);

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and Watcher does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "SnipeekRecordingWatcher"]
    #[ivars = Report]
    struct Watcher;

    unsafe impl NSObjectProtocol for Watcher {}

    unsafe impl SCRecordingOutputDelegate for Watcher {
        #[unsafe(method(recordingOutput:didFailWithError:))]
        fn failed(&self, _output: &SCRecordingOutput, error: &NSError) {
            let _ = self
                .ivars()
                .0
                .send(Err(error.localizedDescription().to_string()));
        }

        #[unsafe(method(recordingOutputDidFinishRecording:))]
        fn finished(&self, _output: &SCRecordingOutput) {
            let _ = self.ivars().0.send(Ok(()));
        }
    }
);

/// Starts recording. Waits for the system, as all here does: call it off the main thread.
pub fn start(options: Options) -> Result<Recording> {
    let running = Some(take(&options, options.path.clone())?);
    Ok(Recording {
        options,
        done: Vec::new(),
        before: 0.,
        running,
    })
}

fn take(options: &Options, path: PathBuf) -> Result<Take> {
    let content = shareable_content()?;
    unsafe {
        let display = content
            .displays()
            .iter()
            .find(|display| display.displayID() == options.display_id)
            .context("the display is gone")?;
        let hidden: Vec<_> = content
            .windows()
            .iter()
            .filter(|window| options.hidden_windows.contains(&window.windowID()))
            .collect();
        let filter = SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &display,
            &NSArray::from_retained_slice(&hidden),
        );
        filter.setIncludeMenuBar(true);
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &configuration(options, f64::from(filter.pointPixelScale())),
            None,
        );
        let settings = SCRecordingOutputConfiguration::new();
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        settings.setOutputURL(&url);
        settings.setOutputFileType(AVFileTypeMPEG4.context("MP4 is not available")?);
        settings.setVideoCodecType(AVVideoCodecTypeH264.context("H.264 is not available")?);
        let (sender, finished) = mpsc::channel();
        let watcher = Watcher::alloc().set_ivars(Report(sender));
        let watcher: Retained<Watcher> = msg_send![super(watcher), init];
        let output = SCRecordingOutput::initWithConfiguration_delegate(
            SCRecordingOutput::alloc(),
            &settings,
            ProtocolObject::from_ref(&*watcher),
        );
        stream
            .addRecordingOutput_error(&output)
            .map_err(|error| anyhow!("{}", error.localizedDescription()))?;
        wait(|done| stream.startCaptureWithCompletionHandler(Some(done)))?;
        Ok(Take {
            stream,
            output,
            _watcher: watcher,
            finished,
            path,
        })
    }
}

impl Recording {
    /// How long the video is so far, without the rests.
    pub fn seconds(&self) -> f64 {
        self.before + self.running.as_ref().map_or(0., Take::seconds)
    }

    pub fn is_paused(&self) -> bool {
        self.running.is_none()
    }

    pub fn pause(&mut self) -> Result<()> {
        if let Some(take) = self.running.take() {
            let seconds = take.seconds();
            self.done.push(take.finish()?);
            self.before += seconds;
        }
        Ok(())
    }

    pub fn resume(&mut self) -> Result<()> {
        if self.running.is_none() {
            let path = part(&self.options.path, self.done.len() + 1);
            self.running = Some(take(&self.options, path)?);
        }
        Ok(())
    }

    /// Ends the recording and waits until the file is complete. When the takes cannot be put
    /// together, they stay next to each other.
    pub fn stop(mut self) -> Result<PathBuf> {
        let last = self.pause();
        // What was recorded before is worth keeping even when the last take is lost.
        if self.done.is_empty() {
            last?;
        }
        let path = self.options.path;
        if self.done.len() > 1 {
            let whole = path.with_extension("whole.mp4");
            video::join(&self.done, &whole)?;
            std::fs::rename(&whole, &path)?;
            for rest in &self.done[1..] {
                let _ = std::fs::remove_file(rest);
            }
        }
        Ok(path)
    }
}

/// Where a later take is written until all are put together.
fn part(path: &Path, number: usize) -> PathBuf {
    path.with_extension(format!("part{number}.mp4"))
}

impl Take {
    fn seconds(&self) -> f64 {
        let seconds = unsafe { self.output.recordedDuration().seconds() };
        if seconds.is_finite() { seconds } else { 0. }
    }

    fn finish(self) -> Result<PathBuf> {
        let stopped = wait(|done| unsafe {
            self.stream.stopCaptureWithCompletionHandler(Some(done));
        });
        match self.finished.recv_timeout(TIMEOUT) {
            Ok(Ok(())) => {
                ensure!(self.path.exists(), "the video was not written");
                Ok(self.path)
            }
            Ok(Err(reason)) => bail!(reason),
            Err(_) => Err(stopped
                .err()
                .unwrap_or_else(|| anyhow!("the video was not finished"))),
        }
    }
}

unsafe fn configuration(options: &Options, scale: f64) -> Retained<SCStreamConfiguration> {
    let area = options.area;
    let scale = if options.sharp { scale } else { 1. };
    // Video is stored in blocks, so both sides must be even.
    let even = |points: f32| ((f64::from(points) * scale / 2.).round() as usize * 2).max(2);
    unsafe {
        let config = SCStreamConfiguration::new();
        config.setSourceRect(CGRect::new(
            CGPoint::new(f64::from(area.x), f64::from(area.y)),
            CGSize::new(f64::from(area.width), f64::from(area.height)),
        ));
        config.setWidth(even(area.width));
        config.setHeight(even(area.height));
        config.setMinimumFrameInterval(CMTime::new(1, options.frames_per_second));
        config.setShowsCursor(options.show_cursor);
        config.setShowMouseClicks(options.show_clicks);
        config.setCapturesAudio(options.system_audio);
        config.setCaptureMicrophone(options.microphone);
        config
    }
}

fn wait(start: impl FnOnce(&block2::DynBlock<dyn Fn(*mut NSError)>)) -> Result<()> {
    let (sender, receiver) = mpsc::channel();
    let done = RcBlock::new(move |error: *mut NSError| {
        let _ = sender.send(if error.is_null() {
            Ok(())
        } else {
            Err(describe(error))
        });
    });
    start(&done);
    receiver
        .recv_timeout(TIMEOUT)
        .context("the screen recorder did not answer")?
}

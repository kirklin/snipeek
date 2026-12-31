//! Still images of displays and windows, taken with ScreenCaptureKit.

use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{AnyThread, Message};
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext,
    CGDataProvider, CGDisplayBounds, CGGetActiveDisplayList, CGImage, CGImageAlphaInfo,
    CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCDisplay, SCScreenshotManager, SCShareableContent,
    SCStreamConfiguration, SCStreamConfigurationPreset, SCWindow,
};
use snipeek_core::{Bitmap, Point, Rect};

use crate::glow;

const TIMEOUT: Duration = Duration::from_secs(5);

/// Carries an Objective-C object from the queue a completion handler runs on.
pub(crate) struct Sendable<T>(pub T);
// SAFETY: ScreenCaptureKit hands over immutable objects that any thread may read.
unsafe impl<T> Send for Sendable<T> {}

/// A display with what is on it at one moment.
pub struct DisplayShot {
    pub display_id: u32,
    /// Where the display lies, in points from the top left of the main display.
    pub frame: Rect,
    pub image: Bitmap,
}

/// What captures of displays have in them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Whether the mouse pointer is seen.
    pub pointer: bool,
    /// Whether light above white is kept beside the picture.
    pub hdr: bool,
}

pub fn has_permission() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Shows the system's request for screen recording, which it does once for each app.
pub fn request_permission() -> bool {
    CGRequestScreenCaptureAccess()
}

/// Captures every display.
pub fn displays(options: Options) -> Result<Vec<DisplayShot>> {
    let content = shareable_content()?;
    let displays = unsafe { content.displays() };
    displays
        .iter()
        .map(|display| capture_display(&display, options))
        .collect()
}

/// Captures the display with a point on it, which is in points from the top left of the main one.
pub fn display_at(at: Point, options: Options) -> Result<DisplayShot> {
    let content = shareable_content()?;
    let displays = unsafe { content.displays() }.to_vec();
    let is_there =
        |display: &&Retained<SCDisplay>| to_rect(unsafe { display.frame() }).contains(at);
    let display = displays.iter().find(is_there).or(displays.first());
    capture_display(display.context("there is no display")?, options)
}

/// The displays and where they lie, in points from the top left of the main one.
pub fn display_frames() -> Vec<(u32, Rect)> {
    let (mut ids, mut count) = ([0; 16], 0);
    // SAFETY: Both pointers are valid, and the list has as many places as it says.
    unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
    ids[..count as usize]
        .iter()
        .map(|id| {
            let CGRect { origin, size } = CGDisplayBounds(*id);
            let (width, height) = (size.width as f32, size.height as f32);
            (
                *id,
                Rect::new(origin.x as f32, origin.y as f32, width, height),
            )
        })
        .collect()
}

/// Captures the same part of a display again and again, as for long pages.
pub struct AreaCapture {
    filter: Retained<SCContentFilter>,
    config: Retained<SCStreamConfiguration>,
}

// SAFETY: Neither object changes after it was made.
unsafe impl Send for AreaCapture {}

impl AreaCapture {
    /// `area` is in points from the top left of the display. The windows in `hidden` are left
    /// out, and what is behind them is seen instead.
    pub fn new(display_id: u32, area: Rect, hidden: &[u32]) -> Result<Self> {
        let content = shareable_content()?;
        unsafe {
            let display = content
                .displays()
                .iter()
                .find(|display| display.displayID() == display_id)
                .context("the display is gone")?;
            let hidden: Vec<_> = content
                .windows()
                .iter()
                .filter(|window| hidden.contains(&window.windowID()))
                .collect();
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &display,
                &NSArray::from_retained_slice(&hidden),
            );
            filter.setIncludeMenuBar(true);
            let config = configuration(&filter);
            let scale = f64::from(filter.pointPixelScale());
            config.setSourceRect(CGRect::new(
                CGPoint::new(f64::from(area.x), f64::from(area.y)),
                CGSize::new(f64::from(area.width), f64::from(area.height)),
            ));
            config.setWidth((f64::from(area.width) * scale).round() as usize);
            config.setHeight((f64::from(area.height) * scale).round() as usize);
            Ok(Self { filter, config })
        }
    }

    pub fn take(&self) -> Result<Bitmap> {
        unsafe { take(&self.filter, &self.config) }
    }
}

/// Captures one window alone, even where others cover it.
pub fn window(window_id: u32, shadow: bool) -> Result<Bitmap> {
    let content = shareable_content()?;
    let window: Retained<SCWindow> = unsafe { content.windows() }
        .iter()
        .find(|window| unsafe { window.windowID() } == window_id)
        .context("the window has closed")?;
    unsafe {
        let filter =
            SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window);
        let config = configuration(&filter);
        config.setIgnoreShadowsSingleWindow(!shadow);
        config.setShouldBeOpaque(false);
        take(&filter, &config)
    }
}

fn capture_display(display: &SCDisplay, options: Options) -> Result<DisplayShot> {
    unsafe {
        let filter = SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            display,
            &NSArray::new(),
        );
        filter.setIncludeMenuBar(true);
        let config = configuration(&filter);
        config.setShowsCursor(options.pointer);
        // Both are asked for at once, so that they show the same moment as nearly as can be.
        let plain = ask(&filter, &config);
        let bright = options.hdr.then(|| {
            let config = SCStreamConfiguration::streamConfigurationWithPreset(
                SCStreamConfigurationPreset::CaptureHDRScreenshotCanonicalDisplay,
            );
            fit(&config, &filter);
            config.setShowsCursor(options.pointer);
            ask(&filter, &config)
        });
        let mut image = bitmap(&*answer(plain)?, filter.pointPixelScale())?;
        if let Some(bright) = bright {
            let picture = answer(bright).and_then(|bright| glow::separate(&bright, &image));
            match picture {
                Ok(Some(picture)) => image = picture,
                Ok(None) => {}
                // The picture alone is what everyone else gets.
                Err(error) => eprintln!("the capture is without HDR: {error:#}"),
            }
        }
        let frame = display.frame();
        Ok(DisplayShot {
            display_id: display.displayID(),
            frame: to_rect(frame),
            image,
        })
    }
}

pub(crate) unsafe fn configuration(filter: &SCContentFilter) -> Retained<SCStreamConfiguration> {
    unsafe {
        let config = SCStreamConfiguration::new();
        fit(&config, filter);
        config.setShowsCursor(false);
        config
    }
}

/// Makes captures as large as what they show, with every pixel of it.
unsafe fn fit(config: &SCStreamConfiguration, filter: &SCContentFilter) {
    unsafe {
        let (size, scale) = (
            filter.contentRect().size,
            f64::from(filter.pointPixelScale()),
        );
        config.setWidth((size.width * scale).round() as usize);
        config.setHeight((size.height * scale).round() as usize);
        config.setCaptureResolution(SCCaptureResolutionType::Best);
    }
}

unsafe fn take(filter: &SCContentFilter, config: &SCStreamConfiguration) -> Result<Bitmap> {
    unsafe { bitmap(&*answer(ask(filter, config))?, filter.pointPixelScale()) }
}

type Asked = mpsc::Receiver<Result<Sendable<Retained<CGImage>>>>;

/// Asks for an image without waiting for it.
unsafe fn ask(filter: &SCContentFilter, config: &SCStreamConfiguration) -> Asked {
    let (sender, receiver) = mpsc::channel();
    let done = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        let result = NonNull::new(image)
            // SAFETY: The handler gets a valid image or null.
            .map(|image| Sendable(unsafe { image.as_ref() }.retain()))
            .ok_or_else(|| describe(error));
        let _ = sender.send(result);
    });
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            filter,
            config,
            Some(&done),
        );
    }
    receiver
}

fn answer(asked: Asked) -> Result<Retained<CGImage>> {
    let image = asked.recv_timeout(TIMEOUT);
    Ok(image.context("the screen capture timed out")??.0)
}

/// Copies an image into memory, in the color space it is already in.
pub fn bitmap(image: &CGImage, scale: f32) -> Result<Bitmap> {
    let (width, height) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    let space = CGImage::color_space(Some(image))
        .or_else(CGColorSpace::new_device_rgb)
        .context("the image has no color space")?;
    let pixels = pixels(image, &space)?;
    let icc = CGColorSpace::icc_data(Some(&space)).map(|data| data.to_vec());
    Ok(Bitmap::new(width as u32, height as u32, scale, pixels)?.with_icc(icc))
}

/// The pixels of an image in a color space, as a [`Bitmap`] has them.
pub(crate) fn pixels(image: &CGImage, space: &CGColorSpace) -> Result<Vec<u8>> {
    let (width, height) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    let mut pixels = vec![0u8; width * height * 4];
    // SAFETY: The buffer holds `height` rows of `width * 4` bytes and outlives the context.
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .context("the image has a color space that cannot be drawn")?;
    let area = CGRect::new(
        CGPoint::new(0., 0.),
        CGSize::new(width as f64, height as f64),
    );
    CGContext::draw_image(Some(&context), area, Some(image));
    drop(context);
    Ok(pixels)
}

/// The image as the system's own frameworks take it.
pub fn cg_image(image: &Bitmap) -> Result<CFRetained<CGImage>> {
    let data = CFData::from_bytes(&image.pixels);
    let provider = CGDataProvider::with_cf_data(Some(&data)).context("the image is empty")?;
    let space = color_space(image).context("the system has no color space for the image")?;
    // SAFETY: The provider holds as many bytes as the sizes say.
    unsafe {
        CGImage::new(
            image.width as usize,
            image.height as usize,
            8,
            32,
            image.width as usize * 4,
            Some(&space),
            CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0),
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .context("the image cannot be handed to the system")
}

/// The color space of an image, sRGB when it does not say.
pub(crate) fn color_space(image: &Bitmap) -> Option<CFRetained<CGColorSpace>> {
    let own = image.icc.as_ref().and_then(|icc| {
        let data = CFData::from_bytes(icc);
        // SAFETY: Color spaces are made from the bytes of a profile, which this is.
        unsafe { CGColorSpace::with_icc_data(Some(&data)) }
    });
    // SAFETY: The name is a constant of the system.
    own.or_else(|| unsafe { CGColorSpace::with_name(Some(kCGColorSpaceSRGB)) })
}

pub(crate) fn shareable_content() -> Result<Retained<SCShareableContent>> {
    let (sender, receiver) = mpsc::channel();
    let done = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: The handler gets a valid object or null.
            let content = unsafe { Retained::retain(content) }.map(Sendable);
            let _ = sender.send(content.ok_or_else(|| describe(error)));
        },
    );
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            false, true, &done,
        );
    }
    Ok(receiver
        .recv_timeout(TIMEOUT)
        .context("listing the displays timed out")??
        .0)
}

pub(crate) fn describe(error: *mut NSError) -> anyhow::Error {
    // SAFETY: The handler gets a valid error or null.
    match unsafe { error.as_ref() } {
        Some(error) => anyhow!("{}", error.localizedDescription()),
        None => anyhow!("the system gave no reason"),
    }
}

pub(crate) fn to_rect(rect: CGRect) -> Rect {
    Rect::new(
        rect.origin.x as f32,
        rect.origin.y as f32,
        rect.size.width as f32,
        rect.size.height as f32,
    )
}

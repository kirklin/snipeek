//! Scrolls a window without the mouse. AppKit gets events on the main thread, which the usual test
//! runner does not leave to a test. The window is beside the displays, where nobody sees it.

use std::time::{Duration, Instant};

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventMask,
    NSPanel, NSScreen, NSScrollView, NSView, NSWindowStyleMask,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize};
use snipeek_core::{Point, Rect};
use snipeek_platform::windows::WindowInfo;
use snipeek_platform::{elements, input};

const SIZE: f64 = 300.;

fn main() {
    let marker = MainThreadMarker::new().expect("tests start on the main thread");
    let app = NSApplication::sharedApplication(marker);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let screens = NSScreen::screens(marker);
    let frames = screens.iter().map(|screen| screen.frame());
    let right = frames.fold(0f64, |right, frame| {
        right.max(frame.origin.x + frame.size.width)
    });
    let height = screens.iter().next().unwrap().frame().size.height;
    let whole = NSRect::new(NSPoint::new(0., 0.), NSSize::new(SIZE, SIZE));

    let place = NSRect::new(NSPoint::new(right + 50., 200.), whole.size);
    let window = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(marker),
        place,
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    let list = NSScrollView::initWithFrame(NSScrollView::alloc(marker), whole);
    let page = NSRect::new(NSPoint::new(0., 0.), NSSize::new(SIZE, 4000.));
    let page = NSView::initWithFrame(NSView::alloc(marker), page);
    list.setDocumentView(Some(&page));
    window.setContentView(Some(&list));
    window.orderFrontRegardless();
    // From the top of the page, which AppKit measures from its foot.
    list.contentView()
        .scrollToPoint(NSPoint::new(0., 4000. - SIZE));

    let frame = window.frame();
    let info = WindowInfo {
        id: window.windowNumber() as u32,
        pid: std::process::id() as i32,
        app: String::new(),
        title: String::new(),
        layer: 0,
        frame: Rect::new(
            frame.origin.x as f32,
            (height - frame.origin.y - SIZE) as f32,
            SIZE as f32,
            SIZE as f32,
        ),
    };
    let at = Point::new(info.frame.x + 100., info.frame.y + 80.);
    let top = || list.contentView().bounds().origin.y;
    // Lets the app work for a while, or until the page has moved from a place.
    let wait = |from: Option<f64>, seconds: f64| {
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        while Instant::now() < end && from.is_none_or(|from| top() == from) {
            // SAFETY: The mode is a constant of the system.
            let event = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&NSDate::dateWithTimeIntervalSinceNow(0.02)),
                unsafe { NSDefaultRunLoopMode },
                true,
            );
            if let Some(event) = event {
                app.sendEvent(&event);
            }
        }
    };
    wait(None, 0.5);

    // What an app makes of the event once it has it.
    let event = input::for_window(&info, at, 120).expect("the system can address windows");
    let event = NSEvent::eventWithCGEvent(&event).unwrap();
    assert_eq!(event.windowNumber(), window.windowNumber());
    let place = event.locationInWindow();
    assert_eq!((place.x, place.y), (100., SIZE - 80.));
    let before = top();
    assert_eq!(before, 4000. - SIZE);
    app.sendEvent(&event);
    wait(Some(before), 2.);
    assert_eq!(before - top(), 120.);
    println!("scrolling: an event for a window scrolls it");

    // The whole way, through the system.
    if !elements::has_permission() {
        return println!("skipped: accessibility access is not allowed");
    }
    let (before, mouse) = (top(), input::mouse());
    input::scroll_window(&info, at, 120);
    wait(Some(before), 5.);
    assert_eq!(before - top(), 120.);
    let now = input::mouse();
    println!("scrolling: the system passes it on, mouse at {mouse:?} and {now:?}");
    if std::env::var_os("CI").is_some() {
        assert_eq!(now, mouse);
    }
}

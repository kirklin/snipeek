//! Fingers on the screen of a Mac. The system gives them to gesture recognizers only: without
//! one it makes clicks of them, and dragging and scrolling do nothing.

use std::cell::{Cell, RefCell};

use anyhow::{Context, Result, bail};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSEvent, NSGestureRecognizer, NSGestureRecognizerState, NSScreen, NSTouch, NSTouchPhase,
    NSTouchTypeMask, NSView,
};
use objc2_foundation::NSPoint;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use snipeek_core::Point;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Started,
    Moved,
    Ended,
    /// It never was meant: a second finger came down, or the system took over.
    Cancelled,
}

/// What fingers do, in points from the top left of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Touch {
    One {
        /// Differs between two touches one after the other.
        id: u64,
        phase: Phase,
        at: Point,
    },
    /// Two fingers around `at`, and by how much they have spread since the last time.
    Two {
        phase: Phase,
        at: Point,
        spread: f32,
    },
}

impl Touch {
    pub fn at(&self) -> Point {
        match self {
            Self::One { at, .. } | Self::Two { at, .. } => *at,
        }
    }
}

/// Makes sense of the fingers on one window.
#[derive(Debug, Default)]
struct Fingers {
    /// The fingers that count, by number and place, at most two.
    down: Vec<(u64, Point)>,
    /// Whether two fingers were down. The one that is left does nothing more.
    pair: bool,
}

impl Fingers {
    fn is_empty(&self) -> bool {
        self.down.is_empty()
    }

    fn middle(&self) -> Point {
        let count = self.down.len().max(1) as f32;
        let (x, y) = self
            .down
            .iter()
            .fold((0., 0.), |(x, y), (_, at)| (x + at.x, y + at.y));
        Point::new(x / count, y / count)
    }

    /// Fingers side by side are never quite in the same place, which `spread` divides by.
    fn distance(&self) -> f32 {
        match self.down.as_slice() {
            [(_, a), (_, b)] => a.distance(*b).max(10.),
            _ => 10.,
        }
    }

    fn start(&mut self, id: u64, at: Point) -> Vec<Touch> {
        let one = |id, phase, at| Touch::One { id, phase, at };
        match self.down.as_slice() {
            [] => {
                self.down.push((id, at));
                self.pair = false;
                vec![one(id, Phase::Started, at)]
            }
            [(first, place)] if !self.pair => {
                let given_up = one(*first, Phase::Cancelled, *place);
                self.down.push((id, at));
                self.pair = true;
                let pair = Touch::Two {
                    phase: Phase::Started,
                    at: self.middle(),
                    spread: 1.,
                };
                vec![given_up, pair]
            }
            _ => Vec::new(),
        }
    }

    fn go(&mut self, moved: &[(u64, Point)]) -> Option<Touch> {
        let distance = self.distance();
        let mut any = false;
        for (id, at) in moved {
            if let Some((_, place)) = self.down.iter_mut().find(|(other, _)| other == id) {
                any |= *place != *at;
                *place = *at;
            }
        }
        if !any {
            return None;
        }
        match self.down.as_slice() {
            [(id, at)] if !self.pair => Some(Touch::One {
                id: *id,
                phase: Phase::Moved,
                at: *at,
            }),
            [_, _] => Some(Touch::Two {
                phase: Phase::Moved,
                at: self.middle(),
                spread: self.distance() / distance,
            }),
            _ => None,
        }
    }

    fn end(&mut self, id: u64, phase: Phase) -> Option<Touch> {
        let index = self.down.iter().position(|(other, _)| *other == id)?;
        let (count, middle) = (self.down.len(), self.middle());
        let (_, at) = self.down.remove(index);
        match count {
            1 if !self.pair => Some(Touch::One { id, phase, at }),
            2 => Some(Touch::Two {
                phase,
                at: middle,
                spread: 1.,
            }),
            _ => None,
        }
    }
}

type Deliver = Box<dyn Fn(Touch, Point)>;

struct Ivars {
    fingers: RefCell<Fingers>,
    known: RefCell<Vec<(Retained<AnyObject>, u64)>>,
    count: Cell<u64>,
    deliver: Deliver,
}

define_class!(
    // SAFETY: A gesture recognizer is made to be subclassed, and this does not implement `Drop`.
    #[unsafe(super(NSGestureRecognizer))]
    #[thread_kind = MainThreadOnly]
    #[name = "SnipeekTouches"]
    #[ivars = Ivars]
    struct Touches;

    impl Touches {
        #[unsafe(method(touchesBeganWithEvent:))]
        fn touches_began(&self, event: &NSEvent) {
            let _: () = unsafe { msg_send![super(self), touchesBeganWithEvent: event] };
            let first = self.ivars().fingers.borrow().is_empty();
            let mut heard = Vec::new();
            for touch in event.touchesMatchingPhase_inView(NSTouchPhase::Began, None).iter() {
                let Some(at) = self.place(&touch).filter(|_| self.is_on_view(&touch)) else {
                    continue;
                };
                let id = self.ivars().count.get() + 1;
                self.ivars().count.set(id);
                self.ivars().known.borrow_mut().push((touch.identity(), id));
                heard.extend(self.ivars().fingers.borrow_mut().start(id, at));
            }
            if self.ivars().fingers.borrow().is_empty() {
                self.setState(NSGestureRecognizerState::Failed);
                return;
            }
            // From the start, or else the system clicks on its own as well.
            self.setState(if first {
                NSGestureRecognizerState::Began
            } else {
                NSGestureRecognizerState::Changed
            });
            self.tell(heard);
        }

        #[unsafe(method(touchesMovedWithEvent:))]
        fn touches_moved(&self, event: &NSEvent) {
            let _: () = unsafe { msg_send![super(self), touchesMovedWithEvent: event] };
            let moved = self.places(event, NSTouchPhase::Moved);
            let heard = self.ivars().fingers.borrow_mut().go(&moved);
            if heard.is_some() {
                self.setState(NSGestureRecognizerState::Changed);
            }
            self.tell(heard);
        }

        #[unsafe(method(touchesEndedWithEvent:))]
        fn touches_ended(&self, event: &NSEvent) {
            let _: () = unsafe { msg_send![super(self), touchesEndedWithEvent: event] };
            self.lift(event, NSTouchPhase::Ended, Phase::Ended);
        }

        #[unsafe(method(touchesCancelledWithEvent:))]
        fn touches_cancelled(&self, event: &NSEvent) {
            let _: () = unsafe { msg_send![super(self), touchesCancelledWithEvent: event] };
            self.lift(event, NSTouchPhase::Cancelled, Phase::Cancelled);
        }

        #[unsafe(method(reset))]
        fn reset(&self) {
            let _: () = unsafe { msg_send![super(self), reset] };
            // The system gave up on fingers that were still there.
            let left: Vec<u64> = self.ivars().known.take().into_iter().map(|(_, id)| id).collect();
            let mut heard = Vec::new();
            for id in left {
                heard.extend(self.ivars().fingers.borrow_mut().end(id, Phase::Cancelled));
            }
            self.tell(heard);
        }

        #[unsafe(method(locationInView:))]
        fn location_in_view(&self, view: Option<&NSView>) -> NSPoint {
            let fingers = self.ivars().fingers.borrow();
            match self.view().filter(|_| !fingers.is_empty()) {
                Some(own) => own.convertPoint_toView(turned(fingers.middle(), &own), view),
                None => NSPoint::ZERO,
            }
        }

        /// The edges that resize a window have recognizers of their own.
        #[unsafe(method(canPreventGestureRecognizer:))]
        fn can_prevent(&self, other: &NSGestureRecognizer) -> bool {
            other.view() == self.view()
        }
    }
);

/// A place from the top left as one of the view, which may count from the bottom.
fn turned(at: Point, view: &NSView) -> NSPoint {
    let y = f64::from(at.y);
    let y = if view.isFlipped() {
        y
    } else {
        view.bounds().size.height - y
    };
    NSPoint::new(f64::from(at.x), y)
}

impl Touches {
    fn new(marker: MainThreadMarker, deliver: Deliver) -> Retained<Self> {
        let this: Allocated<Self> = Self::alloc(marker);
        let this = this.set_ivars(Ivars {
            fingers: RefCell::default(),
            known: RefCell::default(),
            count: Cell::new(0),
            deliver,
        });
        let nobody: Option<&AnyObject> = None;
        let nothing: Option<objc2::runtime::Sel> = None;
        // SAFETY: This is the initializer of the superclass.
        unsafe { msg_send![super(this), initWithTarget: nobody, action: nothing] }
    }

    /// Whether a finger is on the view itself, not on something the system shows inside of it.
    fn is_on_view(&self, touch: &NSTouch) -> bool {
        let Some(view) = self.view() else {
            return false;
        };
        let parent = unsafe { view.superview() };
        parent.is_some_and(|parent| {
            view.hitTest(touch.locationInView(Some(&parent))) == Some(view.clone())
        })
    }

    fn place(&self, touch: &NSTouch) -> Option<Point> {
        let view = self.view()?;
        let at = touch.locationInView(Some(&view));
        let at = turned(Point::new(at.x as f32, at.y as f32), &view);
        Some(Point::new(at.x as f32, at.y as f32))
    }

    /// The known fingers in a phase, by number and place.
    fn places(&self, event: &NSEvent, phase: NSTouchPhase) -> Vec<(u64, Point)> {
        let known = self.ivars().known.borrow();
        event
            .touchesMatchingPhase_inView(phase, None)
            .iter()
            .filter_map(|touch| {
                let identity = touch.identity();
                let (_, id) = known.iter().find(|(known, _)| {
                    // SAFETY: Every object can be compared with every other.
                    unsafe { msg_send![&**known, isEqual: &*identity] }
                })?;
                Some((*id, self.place(&touch)?))
            })
            .collect()
    }

    fn lift(&self, event: &NSEvent, phase: NSTouchPhase, meaning: Phase) {
        let gone = self.places(event, phase);
        if gone.is_empty() {
            return;
        }
        let mut heard = Vec::from_iter(self.ivars().fingers.borrow_mut().go(&gone));
        for (id, _) in &gone {
            heard.extend(self.ivars().fingers.borrow_mut().end(*id, meaning));
            self.ivars()
                .known
                .borrow_mut()
                .retain(|(_, known)| known != id);
        }
        self.setState(match meaning {
            _ if !self.ivars().fingers.borrow().is_empty() => NSGestureRecognizerState::Changed,
            Phase::Cancelled => NSGestureRecognizerState::Cancelled,
            _ => NSGestureRecognizerState::Ended,
        });
        self.tell(heard);
    }

    fn tell(&self, heard: impl IntoIterator<Item = Touch>) {
        // A tap may close the window, and this goes with it.
        let this = self.retain();
        for touch in heard {
            let on_screen = this.on_screen(touch.at()).unwrap_or_default();
            (this.ivars().deliver)(touch, on_screen);
        }
    }

    /// A place of the window from the top left of the main display.
    fn on_screen(&self, at: Point) -> Option<Point> {
        let view = self.view()?;
        let in_window = view.convertPoint_toView(turned(at, &view), None);
        let at = view.window()?.convertPointToScreen(in_window);
        let height = crate::panel::main_height().ok()?;
        Some(Point::new(at.x as f32, (height - at.y) as f32))
    }
}

/// Tells `deliver` what fingers do on a window, and where on the screen: from the top left of the
/// main display. Does nothing on Macs without a screen for that, which need macOS 27.
pub fn listen(
    window: &impl HasWindowHandle,
    deliver: impl Fn(Touch, Point) + 'static,
) -> Result<()> {
    let marker = MainThreadMarker::new().context("windows belong to the main thread")?;
    // SAFETY: The question itself can be put to every class.
    let knows_touch: bool = unsafe {
        msg_send![NSScreen::class(), instancesRespondToSelector: sel!(touchCapabilities)]
    };
    if !knows_touch {
        return Ok(());
    }
    let handle = window
        .window_handle()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        bail!("not an AppKit window");
    };
    // SAFETY: The handle borrows a live view, and this is the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let touches = Touches::new(marker, Box::new(deliver));
    touches.setAllowedTouchTypes(NSTouchTypeMask::Direct);
    view.addGestureRecognizer(&touches);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn a_second_finger_makes_a_pair_of_the_first() {
        let mut fingers = Fingers::default();
        let one = |id, phase, x, y| Touch::One {
            id,
            phase,
            at: at(x, y),
        };
        assert_eq!(
            fingers.start(1, at(100., 100.)),
            [one(1, Phase::Started, 100., 100.)]
        );
        assert_eq!(
            fingers.go(&[(1, at(110., 100.))]),
            Some(one(1, Phase::Moved, 110., 100.))
        );
        let two = |phase, x, y, spread| Touch::Two {
            phase,
            at: at(x, y),
            spread,
        };
        assert_eq!(
            fingers.start(2, at(210., 100.)),
            [
                one(1, Phase::Cancelled, 110., 100.),
                two(Phase::Started, 160., 100., 1.)
            ]
        );
        // Both move at once: twice as far apart, and ten points down.
        assert_eq!(
            fingers.go(&[(1, at(60., 110.)), (2, at(260., 110.))]),
            Some(two(Phase::Moved, 160., 110., 2.))
        );
        assert_eq!(fingers.start(3, at(0., 0.)), []);
        assert_eq!(
            fingers.end(2, Phase::Ended),
            Some(two(Phase::Ended, 160., 110., 1.))
        );
        // The finger that is left does not start to draw.
        assert_eq!(fingers.go(&[(1, at(10., 10.))]), None);
        assert_eq!(fingers.end(1, Phase::Ended), None);
        assert_eq!(
            fingers.start(4, at(5., 5.)),
            [one(4, Phase::Started, 5., 5.)]
        );
    }

    #[test]
    fn fingers_that_rest_say_nothing() {
        let mut fingers = Fingers::default();
        fingers.start(1, at(5., 5.));
        assert_eq!(fingers.go(&[(1, at(5., 5.))]), None);
        assert_eq!(fingers.go(&[(9, at(50., 5.))]), None);
    }
}

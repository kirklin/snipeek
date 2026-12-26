//! How things move: briefly, and never in the way of what the user does next.

use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationElement, AnimationExt, App, ElementId, IntoElement, SpringAnimation,
    SpringConfig, Styled, Window, px,
};
use snipeek_core::Rect;

pub const QUICK: Duration = Duration::from_millis(140);

/// Fast at first, then slowing down to a stop.
pub fn ease(part: f32) -> f32 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

/// Fades an element in while it comes `rise` points up to its place, or down with less than none.
pub fn appear<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    rise: f32,
) -> AnimationElement<E> {
    let animation = Animation::new(QUICK).with_easing(ease);
    element.with_animation(id, animation, move |element, part| {
        let way = rise * (1. - part);
        // The margin on the other side keeps the size of what is around it.
        element.opacity(part).mt(px(way)).mb(px(-way))
    })
}

/// Fades an element out where it is.
pub fn vanish<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
) -> AnimationElement<E> {
    let animation = Animation::new(QUICK).with_easing(ease);
    element.with_animation(id, animation, |element, part| element.opacity(1. - part))
}

/// For what slides from one choice to the next. It takes up a change while it is still moving.
pub fn slide() -> SpringAnimation {
    SpringAnimation::new(SpringConfig::new(900., 52., 1.)).with_epsilon(0.05)
}

/// A rectangle on its way to another one.
#[derive(Default)]
pub struct Glide {
    from: Rect,
    to: Option<Rect>,
    since: Option<Instant>,
}

impl Glide {
    /// Where the rectangle is now if it is to go to `to`. Asks for the next frame on the way.
    pub fn toward(&mut self, to: Rect, window: &Window, cx: &App) -> Rect {
        let now = Instant::now();
        let place = self.at(to, now);
        if cx.reduce_motion() {
            self.since = None;
            return to;
        }
        if self.since.is_some() {
            window.request_animation_frame();
        }
        place
    }

    fn at(&mut self, to: Rect, now: Instant) -> Rect {
        let place = self.place(now);
        match (self.to, place) {
            (Some(old), Some(place)) if old != to => {
                (self.from, self.since) = (place, Some(now));
            }
            _ => {}
        }
        self.to = Some(to);
        let place = self.place(now).unwrap_or(to);
        if self.since.is_some_and(|since| now - since >= QUICK) {
            self.since = None;
        }
        place
    }

    fn place(&self, now: Instant) -> Option<Rect> {
        let to = self.to?;
        let Some(since) = self.since else {
            return Some(to);
        };
        let part = ease((now - since).as_secs_f32() / QUICK.as_secs_f32());
        let mix = |a: f32, b: f32| a + (b - a) * part;
        let (left, top) = (mix(self.from.x, to.x), mix(self.from.y, to.y));
        let (right, bottom) = (
            mix(self.from.right(), to.right()),
            mix(self.from.bottom(), to.bottom()),
        );
        Some(Rect::new(left, top, right - left, bottom - top))
    }

    /// The next place is taken at once.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_glides_and_can_change_its_mind() {
        let (mut glide, start) = (Glide::default(), Instant::now());
        let a = Rect::new(0., 0., 100., 100.);
        let b = Rect::new(200., 0., 100., 100.);
        // There is nowhere to come from yet.
        assert_eq!(glide.at(a, start), a);
        assert_eq!(glide.at(b, start), a);
        let middle = glide.at(b, start + QUICK / 2);
        assert!(middle.x > 100. && middle.x < 200., "{middle:?}");
        // It turns around from where it is.
        let back = glide.at(a, start + QUICK / 2);
        assert_eq!(back, middle);
        assert!(glide.at(a, start + QUICK).x < middle.x);
        assert_eq!(glide.at(a, start + QUICK * 2), a);
        assert!(glide.since.is_none());
    }
}

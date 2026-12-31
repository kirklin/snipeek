//! Where controls go beside a selection so that they stay on the display.

use crate::{Point, Rect};

/// The room between a selection and its controls, and between controls and the edge.
pub const GAP: f32 = 8.;

/// A place for a bar of controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub y: f32,
    /// Whether a second row goes over the bar instead of under it.
    pub second_above: bool,
}

/// Puts a bar under `area`, over it, or inside at its foot. There may be a second row at times,
/// `second` high with the gap to the first. Its room is kept free always, so that the bar stays
/// where it is when the row comes and goes.
pub fn bar(area: &Rect, top: f32, bottom: f32, height: f32, second: f32) -> Bar {
    let under = area.bottom() + GAP;
    let over = area.y - GAP - height;
    let place = |y, second_above| Bar { y, second_above };
    if under + height + second <= bottom {
        place(under, false)
    } else if over - second >= top {
        place(over, true)
    } else if under + height <= bottom {
        place(under, true)
    } else if over >= top {
        place(over, false)
    } else {
        place((area.bottom().min(bottom) - GAP - height).max(top), true)
    }
}

/// Where a bar goes that was dragged with its corner to `at`: there, or as near to it as `free`
/// allows. The second row goes under it unless that would leave the display or cover `area`, and
/// over it is better.
pub fn dragged(
    at: Point,
    (width, height): (f32, f32),
    second: f32,
    area: &Rect,
    free: &Rect,
) -> (f32, Bar) {
    let within = |at: f32, from: f32, to: f32| at.min(to).max(from);
    let x = within(at.x, free.x + GAP, free.right() - width - GAP);
    let y = within(at.y, free.y + GAP, free.bottom() - height - GAP);
    let (under, over) = (y + height + second, y - second);
    let is_clear = |y: f32| Rect::new(x, y, width, second).intersect(area).is_empty();
    let second_above = over >= free.y
        && (under > free.bottom() || (!is_clear(y + height) && is_clear(y - second)));
    (x, Bar { y, second_above })
}

/// A place for a panel whose height depends on what is in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    /// The edge that stays: the lower one when the panel grows upwards.
    pub y: f32,
    pub height: f32,
    pub upwards: bool,
}

/// Finds room for a panel that covers neither `area` nor the bar at `bar`, given as its upper edge
/// and height, unless they leave too little.
pub fn room(area: &Rect, bar: (f32, f32), top: f32, bottom: f32) -> Room {
    const ENOUGH: f32 = 240.;
    const LEAST: f32 = 110.;
    let under = area.bottom().max(bar.0 + bar.1) + GAP;
    let over = area.y.min(bar.0) - GAP;
    let (below, above) = (bottom - under, over - top);
    if below >= ENOUGH || (below >= above && below >= LEAST) {
        Room {
            y: under,
            height: below,
            upwards: false,
        }
    } else if above >= LEAST {
        Room {
            y: over,
            height: above,
            upwards: true,
        }
    } else {
        // Over the selection, but not over the bar.
        let y = if bar.0 > area.y { bar.0 - GAP } else { bottom };
        let limit = if bar.0 > area.y {
            top
        } else {
            bar.0 + bar.1 + GAP
        };
        Room {
            y,
            height: y - limit,
            upwards: true,
        }
    }
}

/// Finds room for a panel to the right of `area` or to the left of it, off the bar and within
/// `free`. Gives its left edge and width as well, or nothing when both sides are too narrow.
pub fn beside(area: &Rect, bar: &Rect, free: &Rect) -> Option<(f32, f32, Room)> {
    const WIDE: f32 = 420.;
    const COMFORTABLE: f32 = 360.;
    const NARROW: f32 = 280.;
    const LEAST: f32 = 160.;
    let (top, bottom) = (free.y + GAP, free.bottom() - GAP);
    let side = |is_right: bool| {
        let space = match is_right {
            true => free.right() - GAP - area.right() - GAP,
            false => area.x - GAP - free.x - GAP,
        };
        let width = space.min(WIDE);
        let x = match is_right {
            true => area.right() + GAP,
            false => area.x - GAP - width,
        };
        // A bar that is wider than the selection reaches into one side, which leaves what is over
        // the bar or under it.
        let is_in_way = bar.x < x + width + GAP && bar.right() + GAP > x;
        let parts = match is_in_way {
            true => [(top, bar.y - GAP), (bar.bottom() + GAP, bottom)],
            false => [(top, bottom), (bottom, bottom)],
        };
        let shared = |(from, to): &(f32, f32)| to.min(area.bottom()) - from.max(area.y);
        let (from, to) = parts
            .into_iter()
            .filter(|(from, to)| to - from >= LEAST)
            .max_by(|a, b| shared(a).total_cmp(&shared(b)))?;
        // Level with the top of the selection, or with its foot when that is far down.
        let (start, end) = (
            area.y.clamp(from, to),
            area.bottom().clamp(from + LEAST, to),
        );
        let room = match to - start >= LEAST.max((end - from).min(LEAST * 1.5)) {
            true => Room {
                y: start,
                height: to - start,
                upwards: false,
            },
            false => Room {
                y: end,
                height: end - from,
                upwards: true,
            },
        };
        (width >= NARROW).then_some((x, width, room))
    };
    let (right, left) = (side(true), side(false));
    match (right, left) {
        (Some(right), Some(left)) if right.1 < COMFORTABLE && left.1 > right.1 => Some(left),
        _ => right.or(left),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: f32 = 0.;
    const BOTTOM: f32 = 1000.;

    fn all_areas() -> impl Iterator<Item = Rect> {
        (0..=20).flat_map(|y| {
            (0..=20 - y).map(move |height| {
                Rect::new(100., y as f32 * 50., 400., (height as f32 * 50.).max(10.))
            })
        })
    }

    #[test]
    fn a_bar_and_its_second_row_stay_on_the_display() {
        for area in all_areas() {
            let bar = bar(&area, TOP, BOTTOM, 36., 40.);
            let first = if bar.second_above { bar.y - 40. } else { bar.y };
            let last = if bar.second_above {
                bar.y + 36.
            } else {
                bar.y + 76.
            };
            assert!(first >= TOP && last <= BOTTOM, "{area:?} {bar:?}");
        }
    }

    #[test]
    fn the_second_row_goes_where_there_is_room() {
        let place = |y, height| bar(&Rect::new(0., y, 400., height), TOP, BOTTOM, 36., 40.);
        assert_eq!(
            place(100., 200.),
            Bar {
                y: 308.,
                second_above: false
            }
        );
        // Nothing fits under the selection.
        assert_eq!(
            place(500., 490.),
            Bar {
                y: 456.,
                second_above: true
            }
        );
        // The whole display.
        assert_eq!(
            place(0., 1000.),
            Bar {
                y: 956.,
                second_above: true
            }
        );
    }

    #[test]
    fn a_dragged_bar_stays_on_the_display_and_its_second_row_off_the_selection() {
        let free = Rect::new(0., 30., 1000., 770.);
        let area = Rect::new(200., 300., 400., 200.);
        let place = |x, y| dragged(Point::new(x, y), (500., 36.), 40., &area, &free);
        let bar = |y, second_above| Bar { y, second_above };
        assert_eq!(place(100., 600.), (100., bar(600., false)));
        // Right over the selection.
        assert_eq!(place(100., 260.), (100., bar(260., true)));
        // In the middle of it there is no better side.
        assert_eq!(place(100., 380.), (100., bar(380., false)));
        assert_eq!(place(-90., -90.), (8., bar(38., false)));
        assert_eq!(place(900., 900.), (492., bar(756., true)));
    }

    #[test]
    fn a_panel_goes_to_the_side_with_room() {
        let free = Rect::new(0., 0., 1200., 800.);
        let under = |area: &Rect| Rect::new(area.right() - 376., area.bottom() + GAP, 376., 36.);
        let place = |area: Rect| beside(&area, &under(&area), &free);
        let (x, width, room) = place(Rect::new(100., 200., 500., 300.)).unwrap();
        assert_eq!((x, width, room.y, room.upwards), (608., 420., 200., false));
        // Only the left has room.
        let (x, width, _) = place(Rect::new(600., 200., 500., 300.)).unwrap();
        assert_eq!((x, width), (172., 420.));
        // Near the foot of the display it grows upwards.
        let (_, _, room) = place(Rect::new(100., 690., 500., 60.)).unwrap();
        assert_eq!((room.y, room.upwards), (750., true));
        assert_eq!(place(Rect::new(100., 200., 1000., 300.)), None);
    }

    #[test]
    fn a_panel_beside_the_selection_covers_neither_that_nor_the_bar() {
        let free = Rect::new(0., 30., 1200., 770.);
        let mut found = 0;
        for index in 0..10 * 10 * 6 * 6 {
            let (column, row) = (index % 10, index / 10 % 10);
            let (wide, tall) = (index / 100 % 6, index / 600);
            let area = Rect::new(
                column as f32 * 118.,
                30. + row as f32 * 75.,
                20. + wide as f32 * 150.,
                20. + tall as f32 * 120.,
            );
            if area.right() > free.right() || area.bottom() > free.bottom() {
                continue;
            }
            let place = bar(&area, free.y, free.bottom() - GAP, 36., 0.);
            let left = (area.right() - 376.).max(GAP);
            let bar = Rect::new(left, place.y, 376., 36.);
            let Some((x, width, room)) = beside(&area, &bar, &free) else {
                continue;
            };
            let y = if room.upwards {
                room.y - room.height
            } else {
                room.y
            };
            let panel = Rect::new(x, y, width, room.height);
            assert!(panel.intersect(&area).is_empty(), "{area:?} {panel:?}");
            assert!(panel.intersect(&bar).is_empty(), "{bar:?} {panel:?}");
            assert_eq!(panel.intersect(&free), panel, "{area:?}");
            assert!(panel.height >= 160. && panel.width >= 280., "{panel:?}");
            found += 1;
        }
        assert!(found > 500, "{found}");
    }

    #[test]
    fn a_panel_stays_on_the_display_and_off_the_bar() {
        for area in all_areas() {
            let bar = bar(&area, TOP, BOTTOM, 36., 0.);
            let room = room(&area, (bar.y, 36.), TOP, BOTTOM);
            let (first, last) = match room.upwards {
                true => (room.y - room.height, room.y),
                false => (room.y, room.y + room.height),
            };
            assert!(first >= TOP && last <= BOTTOM, "{area:?} {room:?}");
            assert!(room.height >= 110., "{area:?} {room:?}");
            assert!(
                last <= bar.y || first >= bar.y + 36.,
                "{area:?} {bar:?} {room:?}"
            );
        }
    }
}

//! Where controls go beside a selection so that they stay on the display.

use crate::Rect;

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

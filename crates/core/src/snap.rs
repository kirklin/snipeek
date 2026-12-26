//! Lining things up with each other while they are moved.

use crate::annotation::union;
use crate::{Point, Rect};

/// A line through what lines up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    pub from: Point,
    pub to: Point,
}

/// How far something still has to go to line up, and with what it does then.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    pub dx: f32,
    pub dy: f32,
    pub guides: Vec<Guide>,
}

/// Lines the edges or the middle of `moving` up with those of the nearest of `others`, when it is
/// within `reach`. `axes` tells whether it may move sideways, and whether up and down.
pub fn snap(moving: &Rect, others: &[Rect], reach: f32, axes: (bool, bool)) -> Snap {
    let nearest = |lines: fn(&Rect) -> [f32; 3]| {
        let own = lines(moving);
        others
            .iter()
            .flat_map(lines)
            .flat_map(|line| own.map(|own| line - own))
            .filter(|way| way.abs() <= reach)
            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
    };
    let across = axes.0.then(|| nearest(upright)).flatten();
    let down = axes.1.then(|| nearest(level)).flatten();
    let (dx, dy) = (across.unwrap_or(0.), down.unwrap_or(0.));
    let place = moving.translate(dx, dy);
    let mut guides = Vec::new();
    if across.is_some() {
        for (x, reach) in shared(&place, others, upright) {
            guides.push(Guide {
                from: Point::new(x, reach.y),
                to: Point::new(x, reach.bottom()),
            });
        }
    }
    if down.is_some() {
        for (y, reach) in shared(&place, others, level) {
            guides.push(Guide {
                from: Point::new(reach.x, y),
                to: Point::new(reach.right(), y),
            });
        }
    }
    Snap { dx, dy, guides }
}

fn upright(rect: &Rect) -> [f32; 3] {
    [rect.x, rect.x + rect.width / 2., rect.right()]
}

fn level(rect: &Rect) -> [f32; 3] {
    [rect.y, rect.y + rect.height / 2., rect.bottom()]
}

/// The lines that `place` has in common with others, each with the area of all that lie on it.
fn shared(place: &Rect, others: &[Rect], lines: fn(&Rect) -> [f32; 3]) -> Vec<(f32, Rect)> {
    const SAME: f32 = 0.5;
    let mut found: Vec<(f32, Rect)> = Vec::new();
    for own in lines(place) {
        for other in others {
            if !lines(other).iter().any(|line| (line - own).abs() < SAME) {
                continue;
            }
            match found.iter_mut().find(|(line, _)| (line - own).abs() < SAME) {
                Some((_, area)) => *area = union(area, other),
                None => found.push((own, union(place, other))),
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: (bool, bool) = (true, true);

    #[test]
    fn the_nearest_line_wins_on_each_axis() {
        let others = [
            Rect::new(100., 0., 50., 50.),
            Rect::new(108., 300., 40., 40.),
        ];
        // Its left edge is 3 from the first and 5 from the second.
        let found = snap(&Rect::new(103., 150., 30., 30.), &others, 6., BOTH);
        assert_eq!((found.dx, found.dy), (-3., 0.));
        assert_eq!(
            found.guides,
            [Guide {
                from: Point::new(100., 0.),
                to: Point::new(100., 180.),
            }]
        );
    }

    #[test]
    fn middles_and_far_edges_line_up_as_well() {
        let other = [Rect::new(0., 0., 100., 100.)];
        let middle = snap(&Rect::new(38., 200., 20., 20.), &other, 5., BOTH);
        assert_eq!(middle.dx, 2.);
        let edge = snap(&Rect::new(300., 78., 20., 20.), &other, 5., BOTH);
        assert_eq!((edge.dx, edge.dy), (0., 2.));
    }

    #[test]
    fn nothing_moves_out_of_reach_or_on_an_axis_that_is_held() {
        let other = [Rect::new(0., 0., 100., 100.)];
        let far = snap(&Rect::new(130., 130., 20., 20.), &other, 5., BOTH);
        assert_eq!(far, Snap::default());
        let held = snap(&Rect::new(2., 3., 7., 9.), &other, 5., (false, true));
        assert_eq!((held.dx, held.dy), (0., -3.));
        assert_eq!(held.guides.len(), 1);
    }
}

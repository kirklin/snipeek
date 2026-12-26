//! What marks can be drawn with, and what can be set for each.

use snipeek_core::annotation::{Annotation, Color, Dash, Look, Shape};
use snipeek_core::text::Font;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Rectangle,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Highlighter,
    Text,
    Step,
    Mosaic,
    Blur,
    Magnifier,
    Spotlight,
}

/// The tools as they stand in the toolbar. Those that share a button do much the same.
pub const GROUPS: [&[Tool]; 8] = [
    &[Tool::Select],
    &[Tool::Rectangle, Tool::Ellipse],
    &[Tool::Arrow, Tool::Line],
    &[Tool::Pen, Tool::Highlighter],
    &[Tool::Text],
    &[Tool::Step],
    &[Tool::Mosaic, Tool::Blur],
    &[Tool::Magnifier, Tool::Spotlight],
];

pub const COLORS: [Color; 6] = [
    [229, 52, 43, 255],
    [245, 166, 35, 255],
    [46, 160, 67, 255],
    [37, 99, 235, 255],
    [24, 24, 27, 255],
    [255, 255, 255, 255],
];

impl Tool {
    pub const ALL: [Self; 13] = [
        Self::Select,
        Self::Rectangle,
        Self::Ellipse,
        Self::Arrow,
        Self::Line,
        Self::Pen,
        Self::Highlighter,
        Self::Text,
        Self::Step,
        Self::Mosaic,
        Self::Blur,
        Self::Magnifier,
        Self::Spotlight,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Select => "v",
            Self::Rectangle => "r",
            Self::Ellipse => "o",
            Self::Arrow => "a",
            Self::Line => "l",
            Self::Pen => "p",
            Self::Highlighter => "h",
            Self::Text => "t",
            Self::Step => "n",
            Self::Mosaic => "m",
            Self::Blur => "b",
            Self::Magnifier => "g",
            Self::Spotlight => "s",
        }
    }

    /// What the settings call it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Rectangle => "rectangle",
            Self::Ellipse => "ellipse",
            Self::Arrow => "arrow",
            Self::Line => "line",
            Self::Pen => "pen",
            Self::Highlighter => "highlighter",
            Self::Text => "text",
            Self::Step => "step",
            Self::Mosaic => "mosaic",
            Self::Blur => "blur",
            Self::Magnifier => "magnifier",
            Self::Spotlight => "spotlight",
        }
    }

    pub fn of(item: &Annotation) -> Self {
        match item.shape {
            Shape::Rectangle { .. } => Self::Rectangle,
            Shape::Ellipse { .. } => Self::Ellipse,
            Shape::Line { .. } => Self::Line,
            Shape::Arrow { .. } => Self::Arrow,
            Shape::Pen { .. } => Self::Pen,
            Shape::Highlighter { .. } => Self::Highlighter,
            Shape::Text { .. } => Self::Text,
            Shape::Step { .. } => Self::Step,
            Shape::Mosaic { .. } => Self::Mosaic,
            Shape::Blur { .. } => Self::Blur,
            Shape::Magnifier { .. } => Self::Magnifier,
            Shape::Spotlight { .. } => Self::Spotlight,
        }
    }

    /// The tools on the same button, this one included.
    pub fn group(self) -> &'static [Self] {
        let group = GROUPS.into_iter().find(|group| group.contains(&self));
        group.unwrap_or(&[])
    }

    pub fn has_color(self) -> bool {
        !matches!(
            self,
            Self::Select | Self::Mosaic | Self::Blur | Self::Spotlight
        )
    }

    /// Whether what lies under the mark can shine through.
    pub fn has_opacity(self) -> bool {
        self.has_color() && self != Self::Magnifier
    }

    /// Whether the mark can be filled, or in the case of text, have a plate behind it.
    pub fn has_fill(self) -> bool {
        matches!(self, Self::Rectangle | Self::Ellipse | Self::Text)
    }

    pub fn has_dash(self) -> bool {
        matches!(
            self,
            Self::Rectangle | Self::Ellipse | Self::Arrow | Self::Line | Self::Pen
        )
    }

    pub fn has_font(self) -> bool {
        self == Self::Text
    }

    pub fn has_two_heads(self) -> bool {
        self == Self::Arrow
    }

    /// Whether the tool stays with a mark after it was drawn, so that it can be changed at once.
    /// The next stroke of the others begins right away.
    pub fn keeps_chosen(self) -> bool {
        !matches!(
            self,
            Self::Pen | Self::Highlighter | Self::Step | Self::Select
        )
    }

    /// The least and the most of its size, in points, and what it starts with.
    pub fn sizes(self) -> Option<(f32, f32, f32)> {
        match self {
            Self::Select | Self::Spotlight => None,
            Self::Text => Some((10., 96., 20.)),
            Self::Step => Some((16., 80., 28.)),
            Self::Mosaic => Some((4., 40., 10.)),
            Self::Blur => Some((2., 40., 8.)),
            Self::Magnifier => Some((30., 200., 64.)),
            // It is drawn five times as wide.
            Self::Highlighter => Some((1., 12., 3.5)),
            _ => Some((1., 30., 3.5)),
        }
    }

    pub fn default_look(self) -> Look {
        Look {
            color: COLORS[0],
            size: self.sizes().map_or(0., |(_, _, usual)| usual),
            filled: false,
            dash: Dash::Solid,
            double: false,
            font: Font::default(),
        }
    }

    /// The size next to another one, larger or smaller. Large sizes change in larger steps.
    pub fn next_size(self, size: f32, larger: bool) -> f32 {
        let Some((least, most, _)) = self.sizes() else {
            return size;
        };
        let step = match size {
            size if size < 8. => 0.5,
            size if size < 32. => 1.,
            _ => 4.,
        };
        let next = if larger { size + step } else { size - step };
        next.clamp(least, most)
    }
}

/// How the mark at hand looks, with sizes in points.
pub fn look_of(item: &Annotation, scale: f32) -> Look {
    let size = match item.shape {
        Shape::Text { size, .. } | Shape::Step { size, .. } => size,
        Shape::Mosaic { block, .. } => block,
        Shape::Blur { radius, .. } | Shape::Magnifier { radius, .. } => radius,
        _ => item.style.width,
    };
    let filled = match item.shape {
        Shape::Text { background, .. } => background,
        _ => item.style.filled,
    };
    let font = match item.shape {
        Shape::Text { font, .. } => font,
        _ => Font::default(),
    };
    Look {
        color: item.style.color,
        size: size / scale,
        filled,
        dash: item.style.dash,
        double: item.style.double,
        font,
    }
}

/// Changes how a mark looks as far as its kind allows. Sizes and fonts are only passed on to marks
/// that are `alike`, made with the tool the look is from.
pub fn put_on(item: &mut Annotation, look: &Look, alike: bool, scale: f32) {
    let tool = Tool::of(item);
    let size = look.size * scale;
    if tool.has_color() {
        item.style.color = look.color;
    }
    if tool.has_dash() {
        item.style.dash = look.dash;
    }
    if tool.has_two_heads() {
        item.style.double = look.double;
    }
    if let Shape::Text { background, .. } = &mut item.shape {
        *background = look.filled;
    } else if tool.has_fill() {
        item.style.filled = look.filled;
    }
    if !alike {
        return;
    }
    if let Shape::Text { font, .. } = &mut item.shape {
        *font = look.font;
    }
    match &mut item.shape {
        Shape::Text { size: old, .. }
        | Shape::Step { size: old, .. }
        | Shape::Mosaic { block: old, .. }
        | Shape::Blur { radius: old, .. }
        | Shape::Magnifier { radius: old, .. } => *old = size,
        Shape::Spotlight { .. } => {}
        _ => item.style.width = size,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use snipeek_core::annotation::Style;
    use snipeek_core::{Point, Rect};

    use super::*;

    #[test]
    fn every_tool_has_a_key_a_name_and_a_button() {
        let keys: HashSet<_> = Tool::ALL.iter().map(|tool| tool.key()).collect();
        let names: HashSet<_> = Tool::ALL.iter().map(|tool| tool.id()).collect();
        assert_eq!((keys.len(), names.len()), (13, 13));
        let shown: Vec<Tool> = GROUPS.into_iter().flatten().copied().collect();
        assert_eq!(shown, Tool::ALL);
    }

    #[test]
    fn a_look_goes_on_and_comes_off_as_it_was() {
        let look = Look {
            color: [1, 2, 3, 90],
            size: 7.,
            filled: true,
            dash: Dash::Dotted,
            double: true,
            font: Font::named("Georgia"),
        };
        let mut arrow = Annotation {
            id: 0,
            shape: Shape::Arrow {
                from: Point::default(),
                to: Point::new(9., 9.),
                bend: 0.,
            },
            style: Style::default(),
        };
        put_on(&mut arrow, &look, true, 2.);
        assert_eq!(arrow.style.width, 14.);
        let back = look_of(&arrow, 2.);
        // An arrow cannot be filled, and there is nothing written in it.
        assert_eq!(
            back,
            Look {
                filled: false,
                font: Font::default(),
                ..look
            }
        );
        let mut words = Annotation {
            shape: Shape::Text {
                at: Point::default(),
                text: "a".into(),
                size: 20.,
                background: false,
                font: Font::default(),
            },
            ..arrow.clone()
        };
        put_on(&mut words, &look, true, 2.);
        let back = look_of(&words, 2.);
        assert_eq!((back.font, back.filled, back.size), (look.font, true, 7.));
        // Another kind of mark takes the color, but keeps its size.
        let mut blur = Annotation {
            shape: Shape::Blur {
                rect: Rect::default(),
                radius: 4.,
            },
            ..arrow.clone()
        };
        put_on(&mut blur, &look, false, 2.);
        assert_eq!(look_of(&blur, 2.).size, 2.);
    }

    #[test]
    fn sizes_stay_within_what_a_tool_can_do() {
        let (least, most, usual) = Tool::Arrow.sizes().unwrap();
        assert_eq!(Tool::Arrow.next_size(usual, true), usual + 0.5);
        assert_eq!(Tool::Arrow.next_size(most, true), most);
        assert_eq!(Tool::Arrow.next_size(least, false), least);
        assert_eq!(Tool::Spotlight.next_size(0., true), 0.);
    }
}

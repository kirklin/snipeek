//! The colors of Snipeek: grays, blue around what is captured and on what is chosen, and one accent,
//! which only measurements use.

use gpui::{App, Global, Hsla, Rgba, WindowAppearance, rgb, rgba};
use snipeek_store::ThemeChoice;

pub const RADIUS: f32 = 6.;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub panel: Hsla,
    /// Behind lists and pictures, a shade off the panel.
    pub sunken: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub line: Hsla,
    pub hover: Hsla,
    /// Behind choices, and the one that holds.
    pub track: Hsla,
    pub raised: Hsla,
    /// A switch that is off.
    pub off: Hsla,
    /// What is done most, and the text on it.
    pub strong: Hsla,
    pub on_strong: Hsla,
    /// The icon of the tool that is in use and the like, on `track`. It is the blue of the frame
    /// around a capture, as much darker or lighter as it takes to be clear on that.
    pub chosen: Hsla,
    pub danger: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub selection: Hsla,
}

impl Global for Theme {}

impl Theme {
    pub fn get(cx: &App) -> Self {
        *cx.global::<Self>()
    }

    pub fn apply(choice: ThemeChoice, cx: &mut App) {
        let dark = match choice {
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
            ThemeChoice::System => matches!(
                cx.window_appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        cx.set_global(if dark { Self::dark() } else { Self::light() });
        cx.refresh_windows();
    }

    fn light() -> Self {
        Self {
            panel: color(0xffffff),
            sunken: color(0xf7f7f7),
            text: color(0x1a1a1a),
            muted: color(0x6e6e6e),
            faint: color(0xa3a3a3),
            line: color(0xe6e6e6),
            hover: color(0xf1f1f1),
            track: color(0xebebeb),
            raised: color(0xffffff),
            off: color(0xd4d4d4),
            strong: color(0x1a1a1a),
            on_strong: color(0xfafafa),
            chosen: color(0x2563eb),
            danger: color(0xc8322b),
            accent: ACCENT.into(),
            on_accent: color(0xffffff),
            selection: rgba(0x1a1a1a26).into(),
        }
    }

    fn dark() -> Self {
        Self {
            panel: color(0x1f1f1f),
            sunken: color(0x181818),
            text: color(0xededed),
            muted: color(0x9e9e9e),
            faint: color(0x6e6e6e),
            line: color(0x313131),
            hover: color(0x2b2b2b),
            track: color(0x303030),
            raised: color(0x4d4d4d),
            off: color(0x474747),
            strong: color(0xededed),
            on_strong: color(0x1a1a1a),
            chosen: color(0x74a9ff),
            danger: color(0xf0675e),
            accent: ACCENT.into(),
            on_accent: color(0xffffff),
            selection: rgba(0xffffff33).into(),
        }
    }
}

/// Behind text in a picture that can be chosen, and behind what is chosen.
pub const READ: Rgba = Rgba { a: 0.12, ..FRAME };
pub const CHOSEN_TEXT: Rgba = Rgba { a: 0.38, ..FRAME };

/// The frame around what is captured, which must be seen at once.
pub const FRAME: Rgba = Rgba {
    r: 0.23,
    g: 0.51,
    b: 0.96,
    a: 1.,
};

/// Lines and labels of measurements, which must stand out from any picture.
const ACCENT: Rgba = Rgba {
    r: 0.96,
    g: 0.27,
    b: 0.13,
    a: 1.,
};

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

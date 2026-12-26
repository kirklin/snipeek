//! Writing colors down and telling how well they read on each other.

/// An sRGB color without alpha.
pub type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorFormat {
    #[default]
    Hex,
    Rgb,
    Hsl,
    Oklch,
}

impl ColorFormat {
    pub const ALL: [Self; 4] = [Self::Hex, Self::Rgb, Self::Hsl, Self::Oklch];

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|format| *format == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    /// The color as CSS takes it.
    pub fn write(self, color: Rgb) -> String {
        let [red, green, blue] = color;
        match self {
            Self::Hex => format!("#{red:02X}{green:02X}{blue:02X}"),
            Self::Rgb => format!("rgb({red}, {green}, {blue})"),
            Self::Hsl => {
                let (hue, saturation, light) = hsl(color);
                format!(
                    "hsl({hue:.0}, {:.0}%, {:.0}%)",
                    saturation * 100.,
                    light * 100.
                )
            }
            Self::Oklch => {
                let (light, chroma, hue) = oklch(color);
                format!("oklch({:.1}% {chroma:.3} {hue:.1})", light * 100.)
            }
        }
    }
}

/// Reads a color written like `#3b82f6`, `#38f` or `rgb(59, 130, 246)`.
pub fn parse(text: &str) -> Option<Rgb> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        let part = |from: usize, to: usize| u8::from_str_radix(&hex[from..to], 16).ok();
        return match hex.len() {
            3 => Some([part(0, 1)? * 17, part(1, 2)? * 17, part(2, 3)? * 17]),
            6 => Some([part(0, 2)?, part(2, 4)?, part(4, 6)?]),
            _ => None,
        };
    }
    let inner = text.strip_prefix("rgb(")?.strip_suffix(')')?;
    let mut parts = inner
        .split([',', ' '])
        .filter(|part| !part.is_empty())
        .map(str::parse);
    let color = [
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    ];
    parts.next().is_none().then_some(color)
}

fn hsl(color: Rgb) -> (f32, f32, f32) {
    let [red, green, blue] = color.map(|channel| f32::from(channel) / 255.);
    let (max, min) = (red.max(green).max(blue), red.min(green).min(blue));
    let (light, spread) = ((max + min) / 2., max - min);
    if spread == 0. {
        return (0., 0., light);
    }
    let saturation = spread / (1. - (2. * light - 1.).abs());
    let sixth = if max == red {
        ((green - blue) / spread).rem_euclid(6.)
    } else if max == green {
        (blue - red) / spread + 2.
    } else {
        (red - green) / spread + 4.
    };
    (sixth * 60., saturation, light)
}

/// A color as hue in degrees, saturation and value, the way it is mixed by hand.
pub fn to_hsv(color: Rgb) -> (f32, f32, f32) {
    let [red, green, blue] = color.map(|channel| f32::from(channel) / 255.);
    let (max, min) = (red.max(green).max(blue), red.min(green).min(blue));
    let saturation = if max == 0. { 0. } else { (max - min) / max };
    (hsl(color).0, saturation, max)
}

pub fn from_hsv(hue: f32, saturation: f32, value: f32) -> Rgb {
    let channel = |offset: f32| {
        let place = (offset + hue / 60.).rem_euclid(6.);
        let part = value - value * saturation * place.min(4. - place).clamp(0., 1.);
        (part * 255.).round() as u8
    };
    [channel(5.), channel(3.), channel(1.)]
}

fn oklch(color: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = color.map(linear);
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let light = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = a.hypot(b);
    // The hue of a gray is noise.
    let hue = if chroma < 0.0005 {
        0.
    } else {
        b.atan2(a).to_degrees().rem_euclid(360.)
    };
    (light, chroma, hue)
}

fn linear(channel: u8) -> f32 {
    let value = f32::from(channel) / 255.;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// How WCAG 2 compares two colors: from 1 for the same to 21 for black on white.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let luminance = |color: Rgb| {
        let [red, green, blue] = color.map(linear);
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The WCAG level a contrast reaches for text of ordinary size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Legibility {
    Fail,
    /// Enough for large text only.
    LargeOnly,
    Aa,
    Aaa,
}

pub fn legibility(contrast: f32) -> Legibility {
    match contrast {
        c if c >= 7. => Legibility::Aaa,
        c if c >= 4.5 => Legibility::Aa,
        c if c >= 3. => Legibility::LargeOnly,
        _ => Legibility::Fail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_can_be_taken_apart_and_mixed_again() {
        assert_eq!(from_hsv(0., 0., 1.), [255, 255, 255]);
        assert_eq!(from_hsv(120., 1., 1.), [0, 255, 0]);
        for color in [[229, 52, 43], [37, 99, 235], [24, 24, 27], [0, 0, 0]] {
            let (hue, saturation, value) = to_hsv(color);
            assert_eq!(from_hsv(hue, saturation, value), color);
        }
    }

    #[test]
    fn colors_are_written_as_css() {
        let color = [59, 130, 246];
        assert_eq!(ColorFormat::Hex.write(color), "#3B82F6");
        assert_eq!(ColorFormat::Rgb.write(color), "rgb(59, 130, 246)");
        assert_eq!(ColorFormat::Hsl.write(color), "hsl(217, 91%, 60%)");
        assert_eq!(ColorFormat::Oklch.write(color), "oklch(62.3% 0.188 259.8)");
        assert_eq!(ColorFormat::Oklch.write([128; 3]), "oklch(60.0% 0.000 0.0)");
    }

    #[test]
    fn written_colors_are_read_back() {
        assert_eq!(parse(" #3B82F6 "), Some([59, 130, 246]));
        assert_eq!(parse("#38f"), Some([51, 136, 255]));
        assert_eq!(parse("rgb(59, 130, 246)"), Some([59, 130, 246]));
        for other in ["#12", "3B82F6", "rgb(1, 2)", "rgb(1, 2, 300)", "#颜色"] {
            assert_eq!(parse(other), None, "{other}");
        }
    }

    #[test]
    fn contrast_matches_the_published_values() {
        assert!((contrast([0; 3], [255; 3]) - 21.).abs() < 0.01);
        // The darkest gray that fails and the lightest that passes on white.
        assert!((contrast([0x76; 3], [255; 3]) - 4.54).abs() < 0.01);
        assert_eq!(
            legibility(contrast([0x77; 3], [255; 3])),
            Legibility::LargeOnly
        );
        assert_eq!(legibility(contrast([0x76; 3], [255; 3])), Legibility::Aa);
    }
}

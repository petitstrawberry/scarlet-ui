//! Colors as people choose them: a hue, how strong it is, and how bright.

use crate::color::Color;
use alloc::string::String;

/// Every part goes from 0 to 1. The hue goes around, with red at both ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hsv {
    pub hue: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub alpha: f32,
}

impl Hsv {
    /// Black and gray have no hue, and black no saturation. These come from
    /// `before`, so that a color that was dragged there finds its way back.
    pub fn new(color: Color, before: Hsv) -> Self {
        let [r, g, b] = [color.r, color.g, color.b].map(|part| part.clamp(0.0, 1.0));
        let max = r.max(g).max(b);
        let range = max - r.min(g).min(b);
        let hue = if range <= 0.0 {
            before.hue
        } else {
            let sixths = if max == r {
                (g - b) / range
            } else if max == g {
                (b - r) / range + 2.0
            } else {
                (r - g) / range + 4.0
            };
            let hue = sixths / 6.0;
            if hue < 0.0 { hue + 1.0 } else { hue }
        };
        Self {
            hue,
            saturation: if max > 0.0 {
                range / max
            } else {
                before.saturation
            },
            brightness: max,
            alpha: color.a.clamp(0.0, 1.0),
        }
    }

    pub fn color(self) -> Color {
        // How much of one part there is, which is one third of the circle wide.
        let part = |at: f32| {
            let hue = self.hue + at;
            let distance = (hue - libm::floorf(hue)) * 6.0 - 3.0;
            let pure = (distance.abs() - 1.0).clamp(0.0, 1.0);
            self.brightness * (1.0 - self.saturation * (1.0 - pure))
        };
        Color::rgba_f32(part(0.0), part(2.0 / 3.0), part(1.0 / 3.0), self.alpha)
    }

    /// The strongest color with this hue.
    pub fn pure(hue: f32) -> Color {
        let pure = Self {
            hue,
            saturation: 1.0,
            brightness: 1.0,
            alpha: 1.0,
        };
        pure.color()
    }
}

/// Whether two colors look the same on a screen.
pub(super) fn is_near(a: Color, b: Color) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5 / 255.0;
    near(a.r, b.r) && near(a.g, b.g) && near(a.b, b.b) && near(a.a, b.a)
}

fn byte(part: f32) -> u8 {
    libm::roundf(part.clamp(0.0, 1.0) * 255.0) as u8
}

/// As `#1E90FF`, or `#1E90FF80` with an opacity.
pub(super) fn to_hex(color: Color, opacity: bool) -> String {
    let [r, g, b, a] = [color.r, color.g, color.b, color.a].map(byte);
    if opacity && a != 255 {
        alloc::format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    } else {
        alloc::format!("#{r:02X}{g:02X}{b:02X}")
    }
}

/// Three, four, six or eight digits, with or without `#`, as in a style sheet.
pub(super) fn from_hex(text: &str) -> Option<Color> {
    let mut digits = [0_u8; 8];
    let mut count = 0;
    let text = text.trim();
    for c in text.strip_prefix(['#', '＃']).unwrap_or(text).chars() {
        // Full-width letters and digits, as input methods write them.
        let c = match c {
            '！'..='～' => char::from_u32(c as u32 - '！' as u32 + '!' as u32)?,
            c => c,
        };
        *digits.get_mut(count)? = c.to_digit(16)? as u8;
        count += 1;
    }
    let part = |index: usize| match count {
        3 | 4 => digits[index] * 17,
        _ => digits[2 * index] * 16 + digits[2 * index + 1],
    };
    let alpha = match count {
        3 | 6 => 255,
        4 | 8 => part(3),
        _ => return None,
    };
    Some(Color::rgba(part(0), part(1), part(2), alpha))
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Hsv = Hsv {
        hue: 0.7,
        saturation: 0.4,
        brightness: 1.0,
        alpha: 1.0,
    };

    #[test]
    fn every_color_comes_back() {
        for (r, g, b) in (0..=255_u8)
            .step_by(15)
            .flat_map(|r| (0..=255_u8).step_by(15).map(move |g| (r, g)))
            .flat_map(|(r, g)| (0..=255_u8).step_by(15).map(move |b| (r, g, b)))
        {
            let color = Color::rgba(r, g, b, 128_u8);
            let hsv = Hsv::new(color, START);
            assert!(is_near(hsv.color(), color), "{color:?} {hsv:?}");
            assert_eq!(from_hex(&to_hex(color, true)), Some(color));
        }
        let red = Hsv::pure(0.0);
        assert_eq!(red, Color::RED);
        assert!(is_near(Hsv::pure(1.0 / 3.0), Color::GREEN));
        assert!(is_near(Hsv::pure(2.0 / 3.0), Color::BLUE));
    }

    #[test]
    fn gray_and_black_keep_what_they_do_not_have() {
        assert_eq!(Hsv::new(Color::gray(0.5), START).hue, START.hue);
        assert_eq!(Hsv::new(Color::gray(0.5), START).saturation, 0.0);
        let black = Hsv::new(Color::BLACK, START);
        assert_eq!((black.hue, black.saturation), (START.hue, START.saturation));
    }

    #[test]
    fn hexadecimal_numbers_are_read_as_they_are_written() {
        let orange = Color::rgb(255_u8, 136_u8, 0_u8);
        for text in ["#FF8800", "ff8800", " #f80 ", "#F80F", "＃ｆ８０"] {
            assert_eq!(from_hex(text), Some(orange), "{text}");
        }
        for text in ["", "#", "#12", "#12345", "#1234567", "#123456789", "#ggg"] {
            assert_eq!(from_hex(text), None, "{text}");
        }
        assert_eq!(to_hex(orange, true), "#FF8800");
        assert_eq!(to_hex(orange.with_opacity(0.5), true), "#FF880080");
        assert_eq!(to_hex(orange.with_opacity(0.5), false), "#FF8800");
    }
}

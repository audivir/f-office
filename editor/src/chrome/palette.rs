//! The colors of the text color and highlight color palettes: Word's palette of the document's
//! theme colors with their tints and shades, Word's standard colors, and Word's highlight colors.

use gpui::{Hsla, Rgba};

use super::command::{Rgb, ThemeColorSlot, ThemeShade, highlight_rgb};
use crate::contract::HighlightColor;

/// The colors of the document theme's color scheme, in the order of [`ThemeColorSlot::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThemeColors(pub [Rgb; 10]);

impl ThemeColors {
    /// The color of one slot.
    pub fn get(&self, slot: ThemeColorSlot) -> Rgb {
        let [
            bg1,
            tx1,
            bg2,
            tx2,
            accent1,
            accent2,
            accent3,
            accent4,
            accent5,
            accent6,
        ] = self.0;
        match slot {
            ThemeColorSlot::Background1 => bg1,
            ThemeColorSlot::Text1 => tx1,
            ThemeColorSlot::Background2 => bg2,
            ThemeColorSlot::Text2 => tx2,
            ThemeColorSlot::Accent1 => accent1,
            ThemeColorSlot::Accent2 => accent2,
            ThemeColorSlot::Accent3 => accent3,
            ThemeColorSlot::Accent4 => accent4,
            ThemeColorSlot::Accent5 => accent5,
            ThemeColorSlot::Accent6 => accent6,
        }
    }
}

/// Word's ten standard colors, with their names.
pub const STANDARD_COLORS: [(Rgb, &str); 10] = [
    (Rgb(0xC00000), "Dark Red"),
    (Rgb(0xFF0000), "Red"),
    (Rgb(0xFFC000), "Orange"),
    (Rgb(0xFFFF00), "Yellow"),
    (Rgb(0x92D050), "Light Green"),
    (Rgb(0x00B050), "Green"),
    (Rgb(0x00B0F0), "Light Blue"),
    (Rgb(0x0070C0), "Blue"),
    (Rgb(0x002060), "Dark Blue"),
    (Rgb(0x7030A0), "Purple"),
];

/// The color that Word draws for automatic text on a light page.
pub const AUTOMATIC: Rgb = Rgb(0x000000);

/// The five tints and shades that Word's palette offers under a theme color, from the color's
/// lightness: darker steps under white and very light colors, lighter steps under black and very
/// dark colors, and three lighter and two darker steps under the others.
pub fn shades(base: Rgb) -> [ThemeShade; 5] {
    use ThemeShade::{Darker, Lighter};
    let lightness = hsla(base).l;
    if lightness >= 1.0 {
        [Darker(5), Darker(15), Darker(25), Darker(35), Darker(50)]
    } else if lightness <= 0.0 {
        [
            Lighter(50),
            Lighter(35),
            Lighter(25),
            Lighter(15),
            Lighter(5),
        ]
    } else if lightness > 0.8 {
        [Darker(10), Darker(25), Darker(50), Darker(75), Darker(90)]
    } else if lightness < 0.2 {
        [
            Lighter(90),
            Lighter(75),
            Lighter(50),
            Lighter(25),
            Lighter(10),
        ]
    } else {
        [
            Lighter(80),
            Lighter(60),
            Lighter(40),
            Darker(25),
            Darker(50),
        ]
    }
}

/// The color of a tint or shade of a theme color: lighter moves the lightness toward white by the
/// percentage, darker moves it toward black.
pub fn shaded(base: Rgb, shade: ThemeShade) -> Hsla {
    let color = hsla(base);
    let lightness = match shade {
        ThemeShade::Base => color.l,
        ThemeShade::Lighter(percent) => color.l + (1.0 - color.l) * f32::from(percent) / 100.0,
        ThemeShade::Darker(percent) => color.l * (1.0 - f32::from(percent) / 100.0),
    };
    Hsla {
        l: lightness,
        ..color
    }
}

/// The name of a swatch of the theme colors: the slot, and the tint or shade.
pub fn shade_label(slot: ThemeColorSlot, shade: ThemeShade) -> String {
    match shade {
        ThemeShade::Base => slot.label().to_owned(),
        ThemeShade::Lighter(percent) => format!("{}, Lighter {percent}%", slot.label()),
        ThemeShade::Darker(percent) => format!("{}, Darker {percent}%", slot.label()),
    }
}

/// The RGB color of a tint or shade of a theme color, which the text color command carries.
pub fn shaded_rgb(base: Rgb, shade: ThemeShade) -> Rgb {
    let color = shaded(base, shade).to_rgb();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    Rgb((channel(color.r) << 16) | (channel(color.g) << 8) | channel(color.b))
}

/// The color that a text color, given as Word's hex or `None` for automatic, shows in the toolbar's
/// color bar.
pub fn text_color_hsla(hex: Option<&str>) -> Hsla {
    hsla(hex.and_then(Rgb::from_hex).unwrap_or(AUTOMATIC))
}

/// The color that a highlight shows in the toolbar's color bar.
pub fn highlight_hsla(color: HighlightColor) -> Hsla {
    hsla(highlight_rgb(color))
}

/// An RGB color as GPUI's color.
pub fn hsla(rgb: Rgb) -> Hsla {
    let color: Rgba = gpui::rgb(rgb.0);
    color.into()
}

#[cfg(test)]
mod tests {
    use super::{Rgb, ThemeShade, shaded, shaded_rgb, shades};

    #[test]
    fn white_and_black_get_word_s_own_steps() {
        assert_eq!(shades(Rgb(0xFFFFFF))[0], ThemeShade::Darker(5));
        assert_eq!(shades(Rgb(0x000000))[0], ThemeShade::Lighter(50));
    }

    #[test]
    fn a_middle_color_gets_three_lighter_and_two_darker_steps() {
        let steps = shades(Rgb(0x4472C4));
        assert_eq!(steps[0], ThemeShade::Lighter(80));
        assert_eq!(steps[4], ThemeShade::Darker(50));
    }

    #[test]
    fn lighter_and_darker_move_the_lightness() {
        let base = shaded(Rgb(0x4472C4), ThemeShade::Base).l;
        assert!(shaded(Rgb(0x4472C4), ThemeShade::Lighter(80)).l > base);
        assert!(shaded(Rgb(0x4472C4), ThemeShade::Darker(50)).l < base);
    }

    #[test]
    fn a_shade_has_one_rgb_color() {
        assert_eq!(shaded_rgb(Rgb(0x4472C4), ThemeShade::Base), Rgb(0x4472C4));
        assert_eq!(shaded_rgb(Rgb(0xFFFFFF), ThemeShade::Base), Rgb(0xFFFFFF));
        assert_eq!(
            shaded_rgb(Rgb(0x000000), ThemeShade::Lighter(50)),
            Rgb(0x808080)
        );
    }
}

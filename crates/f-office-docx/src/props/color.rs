//! Colors as properties write them: text colors, shading and highlights.

use f_office_drawingml::color::{LightnessStep, SchemeSlot};
use f_office_paint::Rgb;
use f_office_units::scale::THOUSANDTHS;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use crate::ns::W;
use crate::params::{HIGHLIGHT_COLORS, SHADING_SHARES};
use crate::reader::PartReader;

/// A text color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    /// Automatic, which is black on a white page.
    Auto,
    /// Red, green and blue.
    Rgb([u8; 3]),
}

impl Color {
    /// The red, green and blue of the color, or `None` for automatic.
    pub(crate) const fn rgb(self) -> Option<Rgb> {
        match self {
            Self::Auto => None,
            Self::Rgb([r, g, b]) => Some(Rgb { r, g, b }),
        }
    }

    /// The color that a line or text of this color draws with on the white page: automatic
    /// is black.
    pub(crate) const fn drawn(self) -> Rgb {
        match self {
            Self::Auto => Rgb::BLACK,
            Self::Rgb([r, g, b]) => Rgb { r, g, b },
        }
    }
}

/// White, as the red, green and blue of a [`Color::Rgb`].
pub const WHITE: [u8; 3] = [u8::MAX; 3];

/// One of the 12 WordprocessingML stripe and cross shading patterns (`ST_Shd`, ECMA-376 Part 1,
/// 17.18.78), in schema order matching [`crate::params::SHADING_PATTERN_BITMAPS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StripeKind {
    /// `horzStripe` — horizontal stripes.
    HorzStripe,
    /// `vertStripe` — vertical stripes.
    VertStripe,
    /// `reverseDiagStripe` — reverse diagonal stripes.
    ReverseDiagStripe,
    /// `diagStripe` — diagonal stripes.
    DiagStripe,
    /// `horzCross` — horizontal cross (4×4 checkerboard in Word for Windows).
    HorzCross,
    /// `diagCross` — diagonal cross.
    DiagCross,
    /// `thinHorzStripe` — thin horizontal stripes.
    ThinHorzStripe,
    /// `thinVertStripe` — thin vertical stripes.
    ThinVertStripe,
    /// `thinReverseDiagStripe` — thin reverse diagonal stripes.
    ThinReverseDiagStripe,
    /// `thinDiagStripe` — thin diagonal stripes.
    ThinDiagStripe,
    /// `thinHorzCross` — thin horizontal cross.
    ThinHorzCross,
    /// `thinDiagCross` — thin diagonal cross.
    ThinDiagCross,
}

impl StripeKind {
    /// Zero-based index into [`crate::params::SHADING_PATTERN_BITMAPS`].
    pub(crate) const fn index(self) -> usize {
        self as usize
    }
}

/// A resolved stripe or cross shading pattern (`w:shd`) with its foreground (`w:color`, black when
/// automatic) and background (`w:fill`, white when automatic) colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ShadingPattern {
    /// Which of the 12 stripe/cross bitmaps to tile.
    pub(crate) kind: StripeKind,
    /// Foreground color (`w:color`), black when omitted or `auto`.
    pub(crate) foreground: Rgb,
    /// Background color (`w:fill`), white when omitted or `auto`.
    pub(crate) background: Rgb,
}

/// A drawn shading fill: either a solid color (`clear`, `solid`, or a `pct*` foreground/background
/// mix) or a tiled 8×8 stripe/cross pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ShadingFill {
    /// Solid fill color.
    Solid(Rgb),
    /// Tiled 8×8 stripe or cross pattern.
    Pattern(ShadingPattern),
}

impl ShadingFill {
    /// Resolves a `(color, pattern)` shading pair into a drawn fill, or `None` when unset or
    /// explicitly cleared.
    pub(crate) const fn of(color: Option<Color>, pattern: Option<ShadingPattern>) -> Option<Self> {
        if let Some(pattern) = pattern {
            Some(Self::Pattern(pattern))
        } else if let Some(color) = color {
            match color.rgb() {
                Some(rgb) => Some(Self::Solid(rgb)),
                None => None,
            }
        } else {
            None
        }
    }

    /// A representative RGB color for this fill (its solid color, or its pattern's background).
    pub(crate) const fn key_color(self) -> Rgb {
        match self {
            Self::Solid(color) => color,
            Self::Pattern(pattern) => pattern.background,
        }
    }
}

/// A pattern of shading: none, a foreground share in thousandths over the fill, or a tiled
/// stripe/cross pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pattern {
    /// No shading (`nil`).
    Nil,
    /// The share of the foreground color.
    Share(i64),
    /// One of the 12 tiled stripe or cross patterns.
    Stripe(StripeKind),
}

/// `ST_Shd`: the percent patterns as their share in [`SHADING_SHARES`], and the 12 stripe and
/// cross patterns as their [`StripeKind`]. A missing pattern is `clear`.
pub(super) const SHADING: &Values<Pattern> = &Values::new(&[
    own("nil", Pattern::Nil),
    own("clear", Pattern::Share(0)),
    own("solid", Pattern::Share(THOUSANDTHS)),
    own(SHADING_SHARES[0].0, Pattern::Share(SHADING_SHARES[0].1)),
    own(SHADING_SHARES[1].0, Pattern::Share(SHADING_SHARES[1].1)),
    own(SHADING_SHARES[2].0, Pattern::Share(SHADING_SHARES[2].1)),
    own(SHADING_SHARES[3].0, Pattern::Share(SHADING_SHARES[3].1)),
    own(SHADING_SHARES[4].0, Pattern::Share(SHADING_SHARES[4].1)),
    own(SHADING_SHARES[5].0, Pattern::Share(SHADING_SHARES[5].1)),
    own(SHADING_SHARES[6].0, Pattern::Share(SHADING_SHARES[6].1)),
    own(SHADING_SHARES[7].0, Pattern::Share(SHADING_SHARES[7].1)),
    own(SHADING_SHARES[8].0, Pattern::Share(SHADING_SHARES[8].1)),
    own(SHADING_SHARES[9].0, Pattern::Share(SHADING_SHARES[9].1)),
    own(SHADING_SHARES[10].0, Pattern::Share(SHADING_SHARES[10].1)),
    own(SHADING_SHARES[11].0, Pattern::Share(SHADING_SHARES[11].1)),
    own(SHADING_SHARES[12].0, Pattern::Share(SHADING_SHARES[12].1)),
    own(SHADING_SHARES[13].0, Pattern::Share(SHADING_SHARES[13].1)),
    own(SHADING_SHARES[14].0, Pattern::Share(SHADING_SHARES[14].1)),
    own(SHADING_SHARES[15].0, Pattern::Share(SHADING_SHARES[15].1)),
    own(SHADING_SHARES[16].0, Pattern::Share(SHADING_SHARES[16].1)),
    own(SHADING_SHARES[17].0, Pattern::Share(SHADING_SHARES[17].1)),
    own(SHADING_SHARES[18].0, Pattern::Share(SHADING_SHARES[18].1)),
    own(SHADING_SHARES[19].0, Pattern::Share(SHADING_SHARES[19].1)),
    own(SHADING_SHARES[20].0, Pattern::Share(SHADING_SHARES[20].1)),
    own(SHADING_SHARES[21].0, Pattern::Share(SHADING_SHARES[21].1)),
    own(SHADING_SHARES[22].0, Pattern::Share(SHADING_SHARES[22].1)),
    own("horzStripe", Pattern::Stripe(StripeKind::HorzStripe)),
    own("vertStripe", Pattern::Stripe(StripeKind::VertStripe)),
    own(
        "reverseDiagStripe",
        Pattern::Stripe(StripeKind::ReverseDiagStripe),
    ),
    own("diagStripe", Pattern::Stripe(StripeKind::DiagStripe)),
    own("horzCross", Pattern::Stripe(StripeKind::HorzCross)),
    own("diagCross", Pattern::Stripe(StripeKind::DiagCross)),
    own(
        "thinHorzStripe",
        Pattern::Stripe(StripeKind::ThinHorzStripe),
    ),
    own(
        "thinVertStripe",
        Pattern::Stripe(StripeKind::ThinVertStripe),
    ),
    own(
        "thinReverseDiagStripe",
        Pattern::Stripe(StripeKind::ThinReverseDiagStripe),
    ),
    own(
        "thinDiagStripe",
        Pattern::Stripe(StripeKind::ThinDiagStripe),
    ),
    own("thinHorzCross", Pattern::Stripe(StripeKind::ThinHorzCross)),
    own("thinDiagCross", Pattern::Stripe(StripeKind::ThinDiagCross)),
]);

/// Reads the solid fill color of a shading element (`w:shd`), returning [`Color::Auto`] for a
/// stripe/cross pattern (which carries no single solid color) and `None` for no fill or `nil`.
#[cfg(test)]
pub(crate) fn read_shading(reader: &mut PartReader, node: NodeId) -> Option<Color> {
    read_shading_full(reader, node).0
}

/// Reads the full fill of a shading element (`w:shd`): a solid color (from `clear`, `solid`, or a
/// `pct*` mix), or `(Some(Color::Auto), Some(pattern))` for any of the 12 stripe/cross patterns,
/// or `(None, None)` for no fill or `w:val="nil"`. Resolves `w:themeColor`/`w:themeTint`/
/// `w:themeShade` for the foreground and `w:themeFill`/`w:themeFillTint`/`w:themeFillShade` for
/// the background against the document theme.
pub(crate) fn read_shading_full(
    reader: &mut PartReader,
    node: NodeId,
) -> (Option<Color>, Option<ShadingPattern>) {
    let pattern = reader.enumeration(node, "val", SHADING);
    shading_fill_full(reader, node, pattern)
}

/// The fill of a shading element with the pattern `pattern` (`None` for a missing pattern or a
/// value outside the type, read as `clear`), as [`read_shading_full`] says.
fn shading_fill_full(
    reader: &mut PartReader,
    node: NodeId,
    pattern: Option<Pattern>,
) -> (Option<Color>, Option<ShadingPattern>) {
    if pattern == Some(Pattern::Nil) {
        return (None, None);
    }
    let fill = read_shading_rgb(reader, node, SHADING_FILL_ATTRS);
    let share = match pattern {
        Some(Pattern::Nil) => return (None, None),
        Some(Pattern::Stripe(kind)) => {
            let [fr, fg, fb] =
                read_shading_rgb(reader, node, FOREGROUND_COLOR_ATTRS).unwrap_or([0; 3]);
            let [br, bg, bb] = fill.unwrap_or(WHITE);
            return (
                Some(Color::Auto),
                Some(ShadingPattern {
                    kind,
                    foreground: Rgb {
                        r: fr,
                        g: fg,
                        b: fb,
                    },
                    background: Rgb {
                        r: br,
                        g: bg,
                        b: bb,
                    },
                }),
            );
        }
        Some(Pattern::Share(share)) => share,
        None => 0,
    };
    if share == 0 {
        return (fill.map(Color::Rgb), None);
    }
    // An automatic foreground is black, also over a dark background, and an automatic
    // background white.
    let front = read_shading_rgb(reader, node, FOREGROUND_COLOR_ATTRS).unwrap_or([0; 3]);
    let back = fill.unwrap_or(WHITE);
    (
        Some(Color::Rgb([
            mix(front[0], back[0], share),
            mix(front[1], back[1], share),
            mix(front[2], back[2], share),
        ])),
        None,
    )
}

/// One channel of a shading's fill: the background `back` moved toward the foreground `front`
/// by `share` thousandths of their difference, to the nearest level, a half toward the
/// foreground.
fn mix(front: u8, back: u8, share: i64) -> u8 {
    let step = (i64::from(front) - i64::from(back)) * share;
    let levels = (step.abs() + THOUSANDTHS / 2) / THOUSANDTHS;
    let mixed = i64::from(back) + levels * step.signum();
    u8::try_from(mixed).unwrap_or(u8::MAX)
}

/// Reads a shading element (`w:shd`) that can replace the fill that its element would inherit:
/// a paragraph's, a run's or a table cell's own, a style's over the style that it is based on, or
/// a table style region's over the style's fill of the whole table. It gives the fill and optional
/// stripe/cross pattern of [`read_shading_full`]; else nothing for a `nil` pattern, which leaves
/// the inherited fill; else what the part's target reads a shading without a fill of its own as,
/// by whether its foreground `w:color` is a color of its own
/// ([`crate::reader::settings::OwnShadings::without_fill`]). An automatic fill without a pattern
/// replaces the inherited fill and draws none.
pub(crate) fn read_own_shading_full(
    reader: &mut PartReader,
    node: NodeId,
) -> (Option<Color>, Option<ShadingPattern>) {
    let pattern = reader.enumeration(node, "val", SHADING);
    let (fill, stripe) = shading_fill_full(reader, node, pattern);
    if fill.is_some() || stripe.is_some() {
        return (fill, stripe);
    }
    if pattern == Some(Pattern::Nil) {
        return (None, None);
    }
    let own_color = read_shading_rgb(reader, node, FOREGROUND_COLOR_ATTRS).is_some();
    (reader.own_shadings().without_fill(own_color), None)
}

/// The 16 colors that a highlight names (`ST_HighlightColor`), in one fixed order: a table of
/// the 16 colors in that order gives each its red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HighlightColor {
    /// `black`.
    Black,
    /// `blue`.
    Blue,
    /// `cyan`.
    Cyan,
    /// `green`.
    Green,
    /// `magenta`.
    Magenta,
    /// `red`.
    Red,
    /// `yellow`.
    Yellow,
    /// `white`.
    White,
    /// `darkBlue`.
    DarkBlue,
    /// `darkCyan`.
    DarkCyan,
    /// `darkGreen`.
    DarkGreen,
    /// `darkMagenta`.
    DarkMagenta,
    /// `darkRed`.
    DarkRed,
    /// `darkYellow`.
    DarkYellow,
    /// `darkGray`.
    DarkGray,
    /// `lightGray`.
    LightGray,
}

impl HighlightColor {
    /// The color's name in `ST_HighlightColor`, such as `yellow` or `darkBlue`.
    #[must_use]
    pub fn name(self) -> &'static str {
        HIGHLIGHT
            .names_of(&Highlight::Color(self))
            .next()
            .unwrap_or("yellow")
    }

    /// The red, green and blue in which Word draws the highlight of the color.
    #[must_use]
    pub fn rgb(self) -> [u8; 3] {
        self.in_table(&HIGHLIGHT_COLORS)
    }

    /// The 16 colors in the order of [`HIGHLIGHT_COLORS`].
    pub(crate) const ALL: [Self; 16] = [
        Self::Black,
        Self::Blue,
        Self::Cyan,
        Self::Green,
        Self::Magenta,
        Self::Red,
        Self::Yellow,
        Self::White,
        Self::DarkBlue,
        Self::DarkCyan,
        Self::DarkGreen,
        Self::DarkMagenta,
        Self::DarkRed,
        Self::DarkYellow,
        Self::DarkGray,
        Self::LightGray,
    ];

    /// The color's red, green and blue in `table`, a table of the 16 names in the order of
    /// [`HIGHLIGHT_COLORS`].
    pub(crate) fn in_table(self, table: &[(&str, [u8; 3]); 16]) -> [u8; 3] {
        let [
            black,
            blue,
            cyan,
            green,
            magenta,
            red,
            yellow,
            white,
            dark_blue,
            dark_cyan,
            dark_green,
            dark_magenta,
            dark_red,
            dark_yellow,
            dark_gray,
            light_gray,
        ] = table.map(|(_, rgb)| rgb);
        match self {
            Self::Black => black,
            Self::Blue => blue,
            Self::Cyan => cyan,
            Self::Green => green,
            Self::Magenta => magenta,
            Self::Red => red,
            Self::Yellow => yellow,
            Self::White => white,
            Self::DarkBlue => dark_blue,
            Self::DarkCyan => dark_cyan,
            Self::DarkGreen => dark_green,
            Self::DarkMagenta => dark_magenta,
            Self::DarkRed => dark_red,
            Self::DarkYellow => dark_yellow,
            Self::DarkGray => dark_gray,
            Self::LightGray => light_gray,
        }
    }
}

/// A run's highlight (`w:highlight`): `none`, no highlight, also over the style's, or a
/// color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Highlight {
    /// `none`.
    None,
    /// One of the 16 colors.
    Color(HighlightColor),
}

impl Highlight {
    /// The highlight's color, or `None` for `none`.
    pub(crate) fn color(self) -> Option<HighlightColor> {
        match self {
            Self::None => None,
            Self::Color(color) => Some(color),
        }
    }
}

/// `ST_HighlightColor`: `none`, no highlight, or one of the 16 colors of
/// [`HIGHLIGHT_COLORS`], each with its name there. Text outside the type counts as
/// missing, so the run takes its style's highlight, where F-Office read it as no highlight
/// before.
pub(crate) const HIGHLIGHT: &Values<Highlight> = &Values::new(&[
    own("none", Highlight::None),
    own(
        HIGHLIGHT_COLORS[0].0,
        Highlight::Color(HighlightColor::ALL[0]),
    ),
    own(
        HIGHLIGHT_COLORS[1].0,
        Highlight::Color(HighlightColor::ALL[1]),
    ),
    own(
        HIGHLIGHT_COLORS[2].0,
        Highlight::Color(HighlightColor::ALL[2]),
    ),
    own(
        HIGHLIGHT_COLORS[3].0,
        Highlight::Color(HighlightColor::ALL[3]),
    ),
    own(
        HIGHLIGHT_COLORS[4].0,
        Highlight::Color(HighlightColor::ALL[4]),
    ),
    own(
        HIGHLIGHT_COLORS[5].0,
        Highlight::Color(HighlightColor::ALL[5]),
    ),
    own(
        HIGHLIGHT_COLORS[6].0,
        Highlight::Color(HighlightColor::ALL[6]),
    ),
    own(
        HIGHLIGHT_COLORS[7].0,
        Highlight::Color(HighlightColor::ALL[7]),
    ),
    own(
        HIGHLIGHT_COLORS[8].0,
        Highlight::Color(HighlightColor::ALL[8]),
    ),
    own(
        HIGHLIGHT_COLORS[9].0,
        Highlight::Color(HighlightColor::ALL[9]),
    ),
    own(
        HIGHLIGHT_COLORS[10].0,
        Highlight::Color(HighlightColor::ALL[10]),
    ),
    own(
        HIGHLIGHT_COLORS[11].0,
        Highlight::Color(HighlightColor::ALL[11]),
    ),
    own(
        HIGHLIGHT_COLORS[12].0,
        Highlight::Color(HighlightColor::ALL[12]),
    ),
    own(
        HIGHLIGHT_COLORS[13].0,
        Highlight::Color(HighlightColor::ALL[13]),
    ),
    own(
        HIGHLIGHT_COLORS[14].0,
        Highlight::Color(HighlightColor::ALL[14]),
    ),
    own(
        HIGHLIGHT_COLORS[15].0,
        Highlight::Color(HighlightColor::ALL[15]),
    ),
]);

/// `ST_ThemeColor`: each slot of the theme's color scheme, the text and background names as
/// the dark and light slots that the settings' default scheme mapping gives them (the
/// settings' own mapping is not read), and `none`, no theme color.
pub(super) const THEME_COLOR: &Values<Option<SchemeSlot>> = &Values::new(&[
    own("dark1", Some(SchemeSlot::Dark1)),
    own("light1", Some(SchemeSlot::Light1)),
    own("dark2", Some(SchemeSlot::Dark2)),
    own("light2", Some(SchemeSlot::Light2)),
    own("accent1", Some(SchemeSlot::Accent1)),
    own("accent2", Some(SchemeSlot::Accent2)),
    own("accent3", Some(SchemeSlot::Accent3)),
    own("accent4", Some(SchemeSlot::Accent4)),
    own("accent5", Some(SchemeSlot::Accent5)),
    own("accent6", Some(SchemeSlot::Accent6)),
    own("hyperlink", Some(SchemeSlot::Hyperlink)),
    own("followedHyperlink", Some(SchemeSlot::FollowedHyperlink)),
    own("none", None),
    own("background1", Some(SchemeSlot::Light1)),
    own("text1", Some(SchemeSlot::Dark1)),
    own("background2", Some(SchemeSlot::Light2)),
    own("text2", Some(SchemeSlot::Dark2)),
]);

/// Attribute names for one WordprocessingML themed color group: the literal hex/auto attribute,
/// the `ST_ThemeColor` slot attribute, and its optional tint and shade modifiers.
#[derive(Clone, Copy)]
struct ThemedColorAttrs {
    value: &'static str,
    theme: &'static str,
    tint: &'static str,
    shade: &'static str,
}

const TEXT_COLOR_ATTRS: ThemedColorAttrs = ThemedColorAttrs {
    value: "val",
    theme: "themeColor",
    tint: "themeTint",
    shade: "themeShade",
};

const FOREGROUND_COLOR_ATTRS: ThemedColorAttrs = ThemedColorAttrs {
    value: "color",
    theme: "themeColor",
    tint: "themeTint",
    shade: "themeShade",
};

const SHADING_FILL_ATTRS: ThemedColorAttrs = ThemedColorAttrs {
    value: "fill",
    theme: "themeFill",
    tint: "themeFillTint",
    shade: "themeFillShade",
};

/// The text color of a `w:color` element: the theme's color that `w:themeColor` names, moved
/// toward white by `w:themeTint` or toward black by `w:themeShade`, in place of the value
/// `w:val`, when the theme has that color; else the value ([`parse_color`]), or `None` when
/// the element gives neither. A tint or shade is a hexadecimal number of any length up to
/// `FF`, such as `0000BF`. A value within one step of each channel of the moved color is the
/// color that Word saved for it, which the lightness form misses by one step on some colors,
/// and it is drawn as it is.
pub(super) fn read_text_color(reader: &mut PartReader, node: NodeId) -> Option<Color> {
    read_themed_color(reader, node, TEXT_COLOR_ATTRS, false)
}

/// The color of a run border (`w:bdr`) or underline (`w:u`) element (`w:color`, `w:themeColor`,
/// `w:themeTint`, `w:themeShade`), resolved against the document theme in the same way as
/// [`read_text_color`].
pub(super) fn read_underline_color(reader: &mut PartReader, node: NodeId) -> Option<Color> {
    read_themed_color(reader, node, FOREGROUND_COLOR_ATTRS, false)
}

/// Resolves one color channel (foreground or background) of a `w:shd` element against the theme,
/// returning `None` for missing, `auto`, or an explicit `none` theme slot.
fn read_shading_rgb(
    reader: &mut PartReader,
    node: NodeId,
    attrs: ThemedColorAttrs,
) -> Option<[u8; 3]> {
    match read_themed_color(reader, node, attrs, true) {
        Some(Color::Rgb(rgb)) => Some(rgb),
        _ => None,
    }
}

fn read_themed_color(
    reader: &mut PartReader,
    node: NodeId,
    attrs: ThemedColorAttrs,
    none_is_auto: bool,
) -> Option<Color> {
    let doc = reader.doc;
    let value = doc.attribute(node, Some(W), attrs.value).map(parse_color);
    let slot = match reader.enumeration(node, attrs.theme, THEME_COLOR) {
        Some(Some(slot)) => slot,
        Some(None) if none_is_auto => return Some(Color::Auto),
        _ => return value,
    };
    let Some(rgb) = reader.scheme().get(slot) else {
        return value;
    };
    let steps = crate::numbers::UCHAR_HEX;
    let step = reader
        .hex(node, attrs.tint, steps.clone())
        .map(LightnessStep::Tint)
        .or_else(|| {
            reader
                .hex(node, attrs.shade, steps)
                .map(LightnessStep::Shade)
        });
    let Rgb { r, g, b } = step.map_or(rgb, |step| step.apply(rgb));
    let moved = [r, g, b];
    match value {
        Some(Color::Rgb(saved)) if saved.iter().zip(moved).all(|(s, m)| s.abs_diff(m) <= 1) => {
            Some(Color::Rgb(saved))
        }
        _ => Some(Color::Rgb(moved)),
    }
}

/// Reads a color such as `FF0080`, six hexadecimal digits ([`Rgb::from_hex`]). Anything else,
/// such as `auto`, is automatic.
pub fn parse_color(value: &str) -> Color {
    Rgb::from_hex(value).map_or(Color::Auto, |Rgb { r, g, b }| Color::Rgb([r, g, b]))
}

/// The page color of the document whose root element is `root`: the color of its
/// `w:background`, or `None` for no page color or an automatic one.
pub(crate) fn read_page_color(doc: &Document, root: NodeId) -> Option<[u8; 3]> {
    let background = doc.child(root, W, "background")?;
    match parse_color(doc.attribute(background, Some(W), "color")?) {
        Color::Rgb(rgb) => Some(rgb),
        Color::Auto => None,
    }
}

#[cfg(test)]
mod tests {
    use f_office_paint::Rgb;

    use super::Color;

    /// Automatic draws black and has no red, green and blue of its own; a color keeps its own.
    #[test]
    fn draws_automatic_black_and_a_color_as_itself() {
        let red = Rgb { r: 255, g: 0, b: 0 };
        assert_eq!(Color::Auto.drawn(), Rgb::BLACK);
        assert_eq!(Color::Auto.rgb(), None);
        assert_eq!(Color::Rgb([255, 0, 0]).drawn(), red);
        assert_eq!(Color::Rgb([255, 0, 0]).rgb(), Some(red));
    }
}

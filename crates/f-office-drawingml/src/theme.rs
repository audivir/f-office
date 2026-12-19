//! What a theme gives shapes: its color scheme, the widths of its line styles, and which of
//! the styles of its format scheme hold what F-Office does not draw.

use f_office_paint::stroke::StrokeCap;
use f_office_units::Length;
use f_office_warnings::Warnings;
use f_office_xml::{Document, NodeId};

use crate::color::{DrawColor, PlaceholderModifiers, SchemeColors};
use crate::dash::{LineDash, ReadDash, read_cap, read_dash};
use crate::effect::{OuterShadow, ShapeBevel, ThemeShadow};
use crate::gradient::{LinearGradient, ShapeFillGradient, ThemeGradient};
use crate::line_end::{LineEnds, ReadEnds, read_ends};
use crate::{A, Feature, Warning, effect, emus_of};

/// The colors, fills, line widths, dashes, ends and outer shadows of a theme (`a:theme`) that
/// shapes refer to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShapeTheme {
    /// The color scheme.
    pub colors: SchemeColors,
    /// The placeholder-color modifiers of the first three fill styles (`a:fillStyleLst`) when
    /// solid `phClr` fills.
    fill_colors: [Option<PlaceholderModifiers>; 3],
    /// The drawable linear gradient fills of the first three fill styles (`a:fillStyleLst`).
    fill_gradients: [Option<ThemeGradient>; 3],
    /// The placeholder-color modifiers of the first three background fill styles
    /// (`a:bgFillStyleLst`) when solid `phClr` fills.
    bg_fill_colors: [Option<PlaceholderModifiers>; 3],
    /// The drawable linear gradient fills of the first three background fill styles
    /// (`a:bgFillStyleLst`).
    bg_fill_gradients: [Option<ThemeGradient>; 3],
    /// The widths of the first three line styles of the format scheme (`a:lnStyleLst`).
    line_widths: [Option<Length>; 3],
    /// The modifiers of the placeholder color of each of the first three line styles, `None`
    /// for a style whose line is not single or whose fill is not a solid placeholder color
    /// with modifiers that F-Office applies ([`PlaceholderModifiers::read`]).
    line_colors: [Option<PlaceholderModifiers>; 3],
    /// The drawable dashes of the first three line styles (`a:lnStyleLst`).
    line_dashes: [Option<LineDash>; 3],
    /// The explicit end caps (`a:ln/@cap`) of the first three line styles (`a:lnStyleLst`).
    line_caps: [Option<StrokeCap>; 3],
    /// The drawable arrowheads of the first three line styles (`a:lnStyleLst`).
    line_ends: [Option<LineEnds>; 3],
    /// The drawable outer shadows of the first three effect styles (`a:effectStyleLst`).
    effect_shadows: [Option<ThemeShadow>; 3],
    /// The drawable top bevels of the first three effect styles (`a:effectStyleLst`).
    effect_bevels: [Option<ShapeBevel>; 3],
    /// Which of the first three styles of each list of the format scheme hold what F-Office
    /// does not draw.
    left_out: LeftOut,
}

/// A style reference of a shape's style, which names a style of a theme's format scheme
/// (`a:fmtScheme`) by its index, counting from 1, with the part of the style that the shape
/// takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StyleReference {
    /// The style of `a:fillRef`: a fill style (`a:fillStyleLst`) for an index from 1 to 999,
    /// and a background fill style (`a:bgFillStyleLst`) from 1001, as 1001 names the first.
    Fill(usize),
    /// The fill and the compound line of the line style of `a:lnRef` (`a:lnStyleLst`).
    Line(usize),
    /// The dash of the line style of `a:lnRef`.
    LineDash(usize),
    /// The ends of the line style of `a:lnRef`.
    LineEnds(usize),
    /// The effect style of `a:effectRef` (`a:effectStyleLst`).
    Effect(usize),
}

/// The index of `a:fillRef` that names the first background fill style; the indices below it
/// name the fill styles.
const FIRST_BACKGROUND_FILL: usize = 1001;

/// Whether each of the first three styles of each list of a theme's format scheme holds what
/// F-Office does not draw where a style reference names it, as [`ShapeTheme::feature`] says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LeftOut {
    /// The fill styles (`a:fillStyleLst`).
    fills: [bool; 3],
    /// The background fill styles (`a:bgFillStyleLst`).
    background_fills: [bool; 3],
    /// The fills and the compound lines of the line styles (`a:lnStyleLst`).
    lines: [bool; 3],
    /// The dashes of the line styles.
    dashed_lines: [bool; 3],
    /// The ends of the line styles.
    ended_lines: [bool; 3],
    /// The effect styles (`a:effectStyleLst`).
    effects: [bool; 3],
}

impl ShapeTheme {
    /// Reads a theme part's root element. A line style's width or a color's name that does not
    /// read counts as missing, with a warning in `warnings`.
    #[must_use]
    pub fn read(doc: &Document, theme: NodeId, warnings: &mut Warnings<Warning>) -> Self {
        let elements = doc.child(theme, A, "themeElements");
        let mut out = Self::default();
        if let Some(clr) = elements.and_then(|node| doc.child(node, A, "clrScheme")) {
            out.colors = SchemeColors::read(doc, clr, warnings);
        }
        if let Some(fmt) = elements.and_then(|node| doc.child(node, A, "fmtScheme")) {
            out.apply_format_scheme(doc, fmt, warnings);
        }
        out
    }

    /// Merges an `<a:themeOverride>` element (`CT_BaseStylesOverride`, ECMA-376 Part 1, 20.1.6.12)
    /// over `self`: an `<a:clrScheme>` child replaces [`Self::colors`], and an `<a:fmtScheme>`
    /// child replaces the format scheme's fill, line, and effect styles; omitted children keep
    /// `self`'s values.
    #[must_use]
    pub fn with_override(
        &self,
        doc: &Document,
        theme_override: NodeId,
        warnings: &mut Warnings<Warning>,
    ) -> Self {
        let mut merged = self.clone();
        if let Some(clr) = doc.child(theme_override, A, "clrScheme") {
            merged.colors = SchemeColors::read(doc, clr, warnings);
        }
        if let Some(fmt) = doc.child(theme_override, A, "fmtScheme") {
            merged.apply_format_scheme(doc, fmt, warnings);
        }
        merged
    }

    /// Replaces the format-scheme fields of `self` with those read from `<a:fmtScheme>` `scheme`.
    fn apply_format_scheme(
        &mut self,
        doc: &Document,
        scheme: NodeId,
        warnings: &mut Warnings<Warning>,
    ) {
        // The styles of the list `list`, each an element `style`, or each element for a list
        // of fills.
        let styles = |list: &str, style: Option<&str>| -> Vec<NodeId> {
            doc.child(scheme, A, list).map_or_default(|list| {
                doc.child_elements(list)
                    .filter(|node| style.is_none_or(|name| doc.is(*node, A, name)))
                    .collect()
            })
        };
        let lines = styles("lnStyleLst", Some("ln"));
        let effect_styles = styles("effectStyleLst", Some("effectStyle"));
        let line_widths = [0, 1, 2].map(|index| {
            lines
                .get(index)
                .and_then(|node| emus_of(doc, *node, "w", warnings))
        });
        let line_colors = [0, 1, 2].map(|index| {
            let line = *lines.get(index)?;
            if !matches!(doc.attribute(line, None, "cmpd"), None | Some("sng")) {
                return None;
            }
            let fill = doc.child(line, A, "solidFill")?;
            PlaceholderModifiers::read(doc, fill, warnings)
        });
        let first_three = |styles: &[NodeId], left_out: fn(&Document, NodeId) -> bool| {
            [0, 1, 2].map(|index| styles.get(index).is_some_and(|node| left_out(doc, *node)))
        };
        let (fill_colors, fill_gradients, fills_left_out) =
            read_fill_styles(doc, &styles("fillStyleLst", None), warnings);
        let (bg_fill_colors, bg_fill_gradients, bg_fills_left_out) =
            read_fill_styles(doc, &styles("bgFillStyleLst", None), warnings);
        let lines_left_out = [0, 1, 2].map(|index| {
            lines.get(index).is_some() && line_colors.get(index).copied().flatten().is_none()
        });
        let parsed_effects = [0, 1, 2].map(|index| {
            effect_styles
                .get(index)
                .map_or((None, None, false), |&node| {
                    effect::effect_style(doc, node, warnings)
                })
        });
        let [
            (shadow0, bevel0, left0),
            (shadow1, bevel1, left1),
            (shadow2, bevel2, left2),
        ] = parsed_effects;
        let line_dashes = [0, 1, 2].map(|index| {
            let line = *lines.get(index)?;
            match read_dash(doc, line) {
                ReadDash::Dashed(dash) => Some(dash),
                ReadDash::Omitted | ReadDash::Solid | ReadDash::Unsupported => None,
            }
        });
        let line_caps = [0, 1, 2].map(|index| lines.get(index).and_then(|&n| read_cap(doc, n)));
        let line_ends = [0, 1, 2].map(|index| {
            let line = *lines.get(index)?;
            match read_ends(doc, line) {
                ReadEnds::Present(ends) if ends.any() => Some(ends),
                ReadEnds::Omitted | ReadEnds::Present(_) | ReadEnds::Unsupported => None,
            }
        });
        self.fill_colors = fill_colors;
        self.fill_gradients = fill_gradients;
        self.bg_fill_colors = bg_fill_colors;
        self.bg_fill_gradients = bg_fill_gradients;
        self.line_widths = line_widths;
        self.line_colors = line_colors;
        self.line_dashes = line_dashes;
        self.line_caps = line_caps;
        self.line_ends = line_ends;
        self.effect_shadows = [shadow0, shadow1, shadow2];
        self.effect_bevels = [bevel0, bevel1, bevel2];
        self.left_out = LeftOut {
            fills: fills_left_out,
            background_fills: bg_fills_left_out,
            lines: lines_left_out,
            dashed_lines: first_three(&lines, |doc, line| {
                read_dash(doc, line) == ReadDash::Unsupported
            }),
            ended_lines: first_three(&lines, |doc, line| {
                read_ends(doc, line) == ReadEnds::Unsupported
            }),
            effects: [left0, left1, left2],
        };
    }

    /// Applies the placeholder-color modifiers of the solid fill style named by `a:fillRef`
    /// `index` (1–3 for `a:fillStyleLst`, 1001–1003 for `a:bgFillStyleLst`) to `color`, returning
    /// `color` unchanged when the slot is absent or not a solid `phClr` style.
    pub(crate) fn fill_color(&self, index: usize, color: DrawColor) -> DrawColor {
        let placeholder = if let Some(background) = index.checked_sub(FIRST_BACKGROUND_FILL - 1) {
            background
                .checked_sub(1)
                .and_then(|slot| self.bg_fill_colors.get(slot))
                .copied()
                .flatten()
        } else {
            index
                .checked_sub(1)
                .and_then(|slot| self.fill_colors.get(slot))
                .copied()
                .flatten()
        };
        match placeholder {
            Some(modifiers) => color.in_place_of(modifiers),
            None => color,
        }
    }

    /// Applies the placeholder-color modifiers of the line style named by `a:lnRef` `index`
    /// (counting from 1) to `color`, returning `color` unchanged when the slot is absent or not
    /// a drawable solid `phClr` line style.
    pub(crate) fn line_color(&self, index: usize, color: DrawColor) -> DrawColor {
        let placeholder = index
            .checked_sub(1)
            .and_then(|slot| self.line_colors.get(slot))
            .copied()
            .flatten();
        match placeholder {
            Some(modifiers) => color.in_place_of(modifiers),
            None => color,
        }
    }

    /// The theme fill gradient at `a:fillRef` `index` (1–3 for `a:fillStyleLst`, 1001–1003 for
    /// `a:bgFillStyleLst`), if that slot holds a drawable linear gradient.
    fn fill_gradient_slot(&self, index: usize) -> Option<&ThemeGradient> {
        if let Some(background) = index.checked_sub(FIRST_BACKGROUND_FILL - 1) {
            self.bg_fill_gradients
                .get(background.checked_sub(1)?)?
                .as_ref()
        } else {
            self.fill_gradients.get(index.checked_sub(1)?)?.as_ref()
        }
    }

    /// Whether the fill style named by `a:fillRef` `index` holds a drawable linear gradient.
    pub(crate) fn has_fill_gradient(&self, index: usize) -> bool {
        self.fill_gradient_slot(index).is_some()
    }

    /// Resolves the drawable gradient fill named by `a:fillRef` `index`, substituting `color`
    /// for `phClr` when the style uses the placeholder color.
    pub(crate) fn fill_gradient(
        &self,
        index: usize,
        color: Option<&DrawColor>,
    ) -> Option<ShapeFillGradient> {
        self.fill_gradient_slot(index)?.resolve(color)
    }

    /// Resolves the linear gradient of `a:fillStyleLst` entry `index` (1-based `1..=3`) with
    /// `color` substituted for `phClr`, or `None` when that fill style is solid or absent.
    #[must_use]
    pub fn fill_style_linear_gradient(
        &self,
        index: usize,
        color: &DrawColor,
    ) -> Option<LinearGradient> {
        match self.fill_gradient(index, Some(color))? {
            ShapeFillGradient::Linear(linear) => Some(linear),
            ShapeFillGradient::Effect(_) => None,
        }
    }

    /// Resolves the outer shadow of `a:effectStyleLst` entry `index` (1-based `1..=3`),
    /// substituting `color` for `phClr` when the shadow uses the placeholder color.
    #[must_use]
    pub fn effect_style_shadow(
        &self,
        index: usize,
        color: Option<&DrawColor>,
    ) -> Option<OuterShadow> {
        self.effect_shadow(index, color)
    }

    /// Returns the top bevel (`a:sp3d/a:bevelT` + `a:scene3d`) of `a:effectStyleLst` entry
    /// `index` (1-based `1..=3`), when present.
    #[must_use]
    pub fn effect_style_bevel(&self, index: usize) -> Option<ShapeBevel> {
        let slot = index.checked_sub(1)?;
        self.effect_bevels.get(slot).copied().flatten()
    }

    /// The drawable dash of the line style at `index` (counting from 1).
    pub(crate) fn line_dash(&self, index: usize) -> Option<&LineDash> {
        let slot = index.checked_sub(1)?;
        self.line_dashes.get(slot)?.as_ref()
    }

    /// The explicit end cap of the line style at `index` (counting from 1).
    pub(crate) fn line_cap(&self, index: usize) -> Option<StrokeCap> {
        let slot = index.checked_sub(1)?;
        self.line_caps.get(slot).copied().flatten()
    }

    /// The drawable arrowheads of the line style at `index` (counting from 1).
    pub(crate) fn line_ends(&self, index: usize) -> Option<LineEnds> {
        let slot = index.checked_sub(1)?;
        self.line_ends.get(slot).copied().flatten()
    }

    /// Whether the effect style at `index` (counting from 1) holds a drawable outer shadow.
    pub(crate) fn has_effect_shadow(&self, index: usize) -> bool {
        index
            .checked_sub(1)
            .and_then(|slot| self.effect_shadows.get(slot))
            .is_some_and(Option::is_some)
    }

    /// The outer shadow of the effect style that `a:effectRef` with `index` (counting from 1)
    /// names, substituting `color` for `phClr` when the style uses the placeholder color.
    pub(crate) fn effect_shadow(
        &self,
        index: usize,
        color: Option<&DrawColor>,
    ) -> Option<OuterShadow> {
        let slot = index.checked_sub(1)?;
        self.effect_shadows.get(slot)?.as_ref()?.resolve(color)
    }

    /// The width of the line style that a style reference (`a:lnRef`) with this index names,
    /// counting from 1.
    #[must_use]
    pub fn line_width(&self, index: usize) -> Option<Length> {
        let index = index.checked_sub(1)?;
        self.line_widths.get(index).copied().flatten()
    }

    /// The color and the width of a line of the line style that a style reference with this
    /// index names, counting from 1, whose color `color` takes the place of the style's
    /// placeholder color: `color` with the placeholder's modifiers after its own, and the
    /// style's width. `None` when the scheme lacks the style or its width, or when the style's
    /// line is not single or its fill not a solid placeholder color with modifiers that
    /// F-Office applies.
    #[must_use]
    pub fn line_style(&self, index: usize, color: DrawColor) -> Option<(DrawColor, Length)> {
        let slot = index.checked_sub(1)?;
        let placeholder = self.line_colors.get(slot).copied().flatten()?;
        Some((color.in_place_of(placeholder), self.line_width(index)?))
    }

    /// The feature that F-Office does not draw in the part of the style that `reference` names,
    /// where a shape takes it: [`Feature::ThemeStyle`] for a fill style other than a solid
    /// placeholder fill with supported modifiers or a drawable linear gradient, a line style
    /// whose fill is another or whose line is not single, or an effect style with an unsupported
    /// effect or a 3-D look; [`Feature::LineDash`] and [`Feature::LineEnd`] for a line style's
    /// unsupported dash and ends. A style that the scheme lacks holds nothing.
    pub(crate) fn feature(&self, reference: StyleReference) -> Option<Feature> {
        let at = |list: &[bool; 3], index: usize| {
            index
                .checked_sub(1)
                .and_then(|index| list.get(index))
                .copied()
                .unwrap_or(false)
        };
        let LeftOut {
            fills,
            background_fills,
            lines,
            dashed_lines,
            ended_lines,
            effects,
        } = &self.left_out;
        let (left_out, feature) = match reference {
            StyleReference::Fill(index) => match index.checked_sub(FIRST_BACKGROUND_FILL - 1) {
                Some(background) => (at(background_fills, background), Feature::ThemeStyle),
                None => (at(fills, index), Feature::ThemeStyle),
            },
            StyleReference::Line(index) => (at(lines, index), Feature::ThemeStyle),
            StyleReference::LineDash(index) => (at(dashed_lines, index), Feature::LineDash),
            StyleReference::LineEnds(index) => (at(ended_lines, index), Feature::LineEnd),
            StyleReference::Effect(index) => (at(effects, index), Feature::ThemeStyle),
        };
        left_out.then_some(feature)
    }
}

/// Reads the first three fill styles of `list` (`a:fillStyleLst` or `a:bgFillStyleLst`): any
/// solid `phClr` modifiers, any drawable linear gradient per slot, and whether each slot holds
/// an unsupported fill style.
fn read_fill_styles(
    doc: &Document,
    list: &[NodeId],
    warnings: &mut Warnings<Warning>,
) -> (
    [Option<PlaceholderModifiers>; 3],
    [Option<ThemeGradient>; 3],
    [bool; 3],
) {
    let mut parse_one = |index: usize| {
        let Some(&node) = list.get(index) else {
            return (None, None, false);
        };
        if let Some(modifiers) = PlaceholderModifiers::read(doc, node, warnings) {
            return (Some(modifiers), None, false);
        }
        match ThemeGradient::read(doc, node) {
            Some(gradient) => (None, Some(gradient), false),
            None => (None, None, true),
        }
    };
    let [(c0, g0, l0), (c1, g1, l1), (c2, g2, l2)] = [0, 1, 2].map(&mut parse_one);
    ([c0, c1, c2], [g0, g1, g2], [l0, l1, l2])
}

#[cfg(test)]
mod tests {
    use super::{ShapeTheme, StyleReference};
    use crate::{A, Feature};
    use f_office_units::Length;
    use f_office_warnings::Warnings;
    use f_office_xml::{Document, Limits};

    #[test]
    fn reads_the_colors_and_line_widths_and_warns_of_a_width_that_does_not_read() {
        let xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="4472C4"/></a:accent1></a:clrScheme><a:fmtScheme><a:lnStyleLst><a:ln w="6350"/><a:ln w="1pt"/><a:ln w="19050 "/></a:lnStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut warnings = Warnings::new();
        let theme = ShapeTheme::read(&doc, doc.root().unwrap(), &mut warnings);
        assert_eq!(theme.line_width(1), Length::from_emus(6_350));
        assert_eq!(theme.line_width(2), Length::from_emus(12_700));
        assert_eq!(theme.line_width(3), None);
        let kinds: Vec<_> = warnings.iter().map(|(w, n)| (w.kind(), n)).collect();
        assert_eq!(kinds, [("drawingml-invalid-value", 1)]);
        assert_eq!((theme.line_width(0), theme.line_width(4)), (None, None));
        assert_ne!(theme.colors, ShapeTheme::default().colors);
    }

    #[test]
    fn says_which_styles_of_the_format_scheme_hold_what_it_does_not_draw() {
        let plain = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
        let scheme = [
            format!(
                r#"<a:fillStyleLst>{plain}<a:gradFill/><a:solidFill><a:schemeClr val="phClr"><a:hueMod val="50000"/></a:schemeClr></a:solidFill></a:fillStyleLst>"#
            ),
            format!(
                r#"<a:lnStyleLst><a:ln w="6350" cmpd="sng">{plain}<a:prstDash val="dash"/></a:ln><a:ln cmpd="dbl">{plain}<a:tailEnd type="triangle"/></a:ln><a:ln><a:noFill/><a:prstDash val="solid"/><a:headEnd type="none"/></a:ln></a:lnStyleLst>"#
            ),
            "<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst><a:outerShdw/></a:effectLst></a:effectStyle></a:effectStyleLst>".to_owned(),
            format!(
                r#"<a:bgFillStyleLst><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>{plain}</a:bgFillStyleLst>"#
            ),
        ]
        .concat();
        let xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:fmtScheme>{scheme}</a:fmtScheme></a:themeElements></a:theme>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let theme = ShapeTheme::read(&doc, doc.root().unwrap(), &mut Warnings::new());
        let style = Some(Feature::ThemeStyle);
        let cases = [
            (StyleReference::Fill(0), None),
            (StyleReference::Fill(1), None),
            (StyleReference::Fill(2), style),
            (StyleReference::Fill(3), style),
            (StyleReference::Fill(4), None),
            (StyleReference::Fill(1000), None),
            (StyleReference::Fill(1001), style),
            (StyleReference::Fill(1002), None),
            // Supported preset dashes are drawn without warning; only unsupported dashes warn.
            (StyleReference::Line(1), None),
            (StyleReference::LineDash(1), None),
            (StyleReference::LineEnds(1), None),
            (StyleReference::Line(2), style),
            (StyleReference::LineDash(2), None),
            (StyleReference::LineEnds(2), None),
            (StyleReference::Line(3), style),
            (StyleReference::LineDash(3), None),
            (StyleReference::LineEnds(3), None),
            (StyleReference::Effect(1), None),
            (StyleReference::Effect(2), style),
            (StyleReference::Effect(3), None),
        ];
        for (reference, feature) in cases {
            assert_eq!(theme.feature(reference), feature, "{reference:?}");
            assert_eq!(ShapeTheme::default().feature(reference), None);
        }
        assert!(theme.line_dash(1).is_some());
        assert!(theme.line_dash(2).is_none());
        assert!(theme.line_ends(2).is_some_and(super::LineEnds::any));
        assert!(theme.line_ends(1).is_none());
    }

    #[test]
    fn gives_a_line_style_with_the_modifiers_of_its_placeholder_after_the_color() {
        use crate::color::{DrawColor, SchemeSlot};
        let fill = |modifiers: &str| {
            format!(
                r#"<a:solidFill><a:schemeClr val="phClr">{modifiers}</a:schemeClr></a:solidFill>"#
            )
        };
        let lines = [
            format!(
                r#"<a:ln w="9525">{}</a:ln>"#,
                fill(r#"<a:shade val="95000"/><a:satMod val="105000"/>"#)
            ),
            format!(r#"<a:ln w="25400">{}</a:ln>"#, fill("")),
            format!(
                r#"<a:ln w="38100">{}</a:ln>"#,
                fill(r#"<a:hueMod val="50000"/>"#)
            ),
        ]
        .concat();
        let xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:clrScheme><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1></a:clrScheme><a:fmtScheme><a:lnStyleLst>{lines}</a:lnStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let theme = ShapeTheme::read(&doc, doc.root().unwrap(), &mut Warnings::new());
        let text = || DrawColor::scheme(SchemeSlot::Dark1).tinted(75_000);
        let drawn = |index| {
            theme.line_style(index, text()).map(|(color, width)| {
                let (rgb, _) = color.resolve(&theme.colors).unwrap();
                (format!("{:02X}{:02X}{:02X}", rgb.r, rgb.g, rgb.b), width)
            })
        };
        assert_eq!(
            drawn(1),
            Some(("868686".to_owned(), Length::from_emus(9_525).unwrap()))
        );
        assert_eq!(
            drawn(2),
            Some(("898989".to_owned(), Length::from_emus(25_400).unwrap()))
        );
        // A hue factor is a modifier that F-Office does not apply.
        assert_eq!(drawn(3), None);
        assert_eq!((drawn(0), drawn(4)), (None, None));
    }

    #[test]
    fn merges_theme_override_schemes_independently_over_base_theme() {
        use crate::color::{DrawColor, SchemeSlot};
        let base_xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements>
                <a:clrScheme>
                    <a:dk1><a:srgbClr val="000000"/></a:dk1>
                    <a:accent1><a:srgbClr val="5B9BD5"/></a:accent1>
                    <a:accent2><a:srgbClr val="ED7D31"/></a:accent2>
                </a:clrScheme>
                <a:fmtScheme>
                    <a:lnStyleLst>
                        <a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
                    </a:lnStyleLst>
                </a:fmtScheme>
            </a:themeElements></a:theme>"#
        );
        let base_doc = Document::parse(base_xml.as_bytes(), &Limits::default()).unwrap();
        let base = ShapeTheme::read(&base_doc, base_doc.root().unwrap(), &mut Warnings::new());
        let apply = |body: &str| {
            let xml = format!(r#"<a:themeOverride xmlns:a="{A}">{body}</a:themeOverride>"#);
            let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
            base.with_override(&doc, doc.root().unwrap(), &mut Warnings::new())
        };
        let summary = |theme: &ShapeTheme| {
            let (rgb, _) = DrawColor::scheme(SchemeSlot::Accent1)
                .resolve(&theme.colors)
                .unwrap();
            let (line_rgb, width) = theme
                .line_style(1, DrawColor::scheme(SchemeSlot::Dark1).tinted(75_000))
                .map(|(color, w)| {
                    let (c, _) = color.resolve(&theme.colors).unwrap();
                    (format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b), w)
                })
                .unwrap();
            (
                format!("{:02X}{:02X}{:02X}", rgb.r, rgb.g, rgb.b),
                line_rgb,
                width,
            )
        };

        assert_eq!(apply(""), base);
        let clr = r#"<a:clrScheme><a:dk1><a:srgbClr val="000000"/></a:dk1><a:accent1><a:srgbClr val="C0504D"/></a:accent1></a:clrScheme>"#;
        let fmt = r#"<a:fmtScheme><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"><a:shade val="95000"/></a:schemeClr></a:solidFill></a:ln></a:lnStyleLst></a:fmtScheme>"#;
        let emu = |n| Length::from_emus(n).unwrap();
        assert_eq!(
            summary(&apply(clr)),
            ("C0504D".to_owned(), "898989".to_owned(), emu(6_350))
        );
        assert_eq!(
            summary(&apply(fmt)),
            ("5B9BD5".to_owned(), "868686".to_owned(), emu(9_525))
        );
        assert_eq!(
            summary(&apply(&format!("{clr}{fmt}"))),
            ("C0504D".to_owned(), "868686".to_owned(), emu(9_525))
        );
    }
}

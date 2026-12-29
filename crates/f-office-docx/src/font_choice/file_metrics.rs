//! The metrics of the target's own files of the families that Word draws characters with when
//! the run's face lacks them, from the font environment's `file_metrics` tables. A glyph stand-in
//! for such a family lays out with them: its line, East Asian room, decorations and scripts are
//! those of the face that Word draws with, while its glyphs and their advances stay its own,
//! except the advance that all emoji of a font of emoji share.

use std::collections::BTreeMap;

use f_office_fonts::{Decoration, FamilyName, FontMetrics, LineMetrics, Os2Metrics, ScriptMetrics};

use super::{FontChoice, metrics_of};
use crate::profile::fonts::{FileMetrics, FileMetricsEntry};
use crate::{ChosenFace, FaceMetrics};

/// The styles of the tables, by name, each with whether it is bold and italic.
const STYLES: [(&str, (bool, bool)); 4] = [
    ("Regular", (false, false)),
    ("Bold", (true, false)),
    ("Italic", (false, true)),
    ("Bold Italic", (true, true)),
];

/// The metrics of the target's files by family and style, from the font environment's
/// `file_metrics` tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TargetFileMetrics(Vec<(FamilyName, (bool, bool), FaceMetrics)>);

impl TargetFileMetrics {
    /// The metrics of the font environment's `file_metrics` tables.
    ///
    /// # Errors
    ///
    /// `file_metrics` when a style is not one of the four, or an entry lacks its units per em or
    /// its metrics.
    pub(crate) fn of(
        table: &BTreeMap<String, BTreeMap<String, FileMetricsEntry>>,
    ) -> Result<Self, &'static str> {
        let mut all = Vec::new();
        for (family, styles) in table {
            for (style, entry) in styles {
                let &(_, bold_italic) = STYLES
                    .iter()
                    .find(|(name, _)| name == style)
                    .ok_or("file_metrics")?;
                let units_per_em = entry
                    .units_per_em
                    .filter(|&units| units > 0)
                    .ok_or("file_metrics")?;
                let file = entry.metrics.as_ref().ok_or("file_metrics")?;
                all.push((
                    FamilyName::new(family.as_str()),
                    bold_italic,
                    FaceMetrics {
                        emoji_advance: file.emoji_advance,
                        ..metrics_of(&font_metrics(units_per_em, file))
                    },
                ));
            }
        }
        Ok(Self(all))
    }

    /// The metrics of the target's file of `family` that Word draws bold and italic with: the
    /// face of that style, else the bold face for bold italic, else the regular face, which
    /// Word makes bold or italic itself.
    fn get(&self, family: &FamilyName, (bold, italic): (bool, bool)) -> Option<&FaceMetrics> {
        let style = |wanted: (bool, bool)| {
            (self.0.iter())
                .find(|(name, of, _)| *of == wanted && family.is(name.as_str()))
                .map(|(_, _, metrics)| metrics)
        };
        style((bold, italic))
            .or_else(|| style((bold, false)))
            .or_else(|| style((false, false)))
    }
}

impl FontChoice<'_> {
    /// `chosen`, a glyph stand-in for `family`, with the metrics of the target's own file of the
    /// family in the style that Word draws bold and italic with, where the font environment
    /// holds them, in the units of the stand-in's face; else as it is.
    pub(super) fn laid_out_as_target(
        &self,
        family: &FamilyName,
        style: (bool, bool),
        mut chosen: ChosenFace,
    ) -> ChosenFace {
        if let Some(target) = self.file_metrics.get(family, style) {
            chosen.metrics = in_units(*target, chosen.metrics.units_per_em);
        }
        chosen
    }
}

/// The metrics `metrics` in font units of `units_per_em` to the em, each value scaled and
/// rounded to the nearest unit, a half away from zero, with the units per em of `metrics` as
/// the target's.
fn in_units(metrics: FaceMetrics, units_per_em: u16) -> FaceMetrics {
    let own = metrics.units_per_em;
    if own == units_per_em || own == 0 {
        return metrics;
    }
    let scale = |value: i64| {
        let scaled = value * i64::from(units_per_em);
        let half = i64::from(own) / 2;
        (scaled + scaled.signum() * half) / i64::from(own)
    };
    let signed = |value: i16| i16::try_from(scale(i64::from(value))).unwrap_or(value);
    let unsigned = |value: u16| u16::try_from(scale(i64::from(value))).unwrap_or(value);
    FaceMetrics {
        units_per_em,
        hhea_ascender: signed(metrics.hhea_ascender),
        hhea_descender: signed(metrics.hhea_descender),
        hhea_line_gap: signed(metrics.hhea_line_gap),
        typo_line_gap: signed(metrics.typo_line_gap),
        descent: unsigned(metrics.descent),
        underline_position: signed(metrics.underline_position),
        underline_thickness: signed(metrics.underline_thickness),
        strikeout_position: signed(metrics.strikeout_position),
        strikeout_thickness: signed(metrics.strikeout_thickness),
        superscript_offset: signed(metrics.superscript_offset),
        subscript_offset: signed(metrics.subscript_offset),
        superscript_size: signed(metrics.superscript_size),
        subscript_size: signed(metrics.subscript_size),
        line_top: unsigned(metrics.line_top),
        script_top: unsigned(metrics.script_top),
        average_width: signed(metrics.average_width),
        target_units_per_em: Some(own),
        emoji_advance: metrics.emoji_advance.map(unsigned),
        ..metrics
    }
}

/// The metrics of a font file of `units_per_em` from the values of its tables.
pub(super) fn font_metrics(units_per_em: u16, file: &FileMetrics) -> FontMetrics {
    let line = |[ascender, descender, line_gap]: [i16; 3]| LineMetrics {
        ascender,
        descender,
        line_gap,
    };
    let script = |[x_size, y_size, x_offset, y_offset]: [i16; 4]| ScriptMetrics {
        x_size,
        y_size,
        x_offset,
        y_offset,
    };
    let decoration = |[position, thickness]: [i16; 2]| Decoration {
        position,
        thickness,
    };
    let [win_ascent, win_descent] = file.win;
    FontMetrics {
        units_per_em,
        hhea: line(file.hhea),
        os2: Some(Os2Metrics {
            average_width: file.average_width,
            typo: line(file.typo),
            win_ascent,
            win_descent,
            use_typo_metrics: file.use_typo_metrics,
            x_height: None,
            cap_height: None,
            strikeout: decoration(file.strikeout),
            subscript: script(file.subscript),
            superscript: script(file.superscript),
            east_asian: file.east_asian,
        }),
        underline: Some(decoration(file.underline)),
    }
}

#[cfg(test)]
mod tests;

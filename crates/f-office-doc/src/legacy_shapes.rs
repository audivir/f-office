//! The DrawingML preset of a legacy shape type (`MSOSPT`) and the adjust
//! values that the preset takes from the shape's own (`adjustValue` to `adjust10Value`,
//! `OPID 0x0147..=0x0150`).
//!
//! Word draws a legacy shape as the preset of the same name, with the flowchart process box with
//! rounded corners as a rounded rectangle. A legacy adjust value lies on a grid of 21,600 units
//! across the shape, and the preset takes it in 100,000ths of its own measure: the value itself,
//! its distance from the middle of the grid, its distance from the far end, or the band that it
//! leaves between both ends. The grid stretches across the width and down the height of the shape
//! separately, so a value that the preset measures by the shape's shorter side takes the ratio of
//! the grid's length to that side. A shape that sets no adjust value has the default of its type,
//! which can differ from the preset's own default.

use std::fmt::Write as _;

/// The units of a legacy shape's grid, across its width and down its height.
const GRID: i64 = 21_600;
/// The units of a preset's adjust values for the whole of their measure.
const PRESET_WHOLE: i64 = 100_000;

/// How a preset's adjust value follows from a legacy adjust value `v` on the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Measure {
    /// `v` itself.
    Ratio,
    /// The distance of `v` from the middle of the grid, `v - 10,800`.
    Center,
    /// The distance of `v` from the far end of the grid, `21,600 - v`.
    End,
    /// The band between `v` and as far from the other end, `21,600 - 2v`.
    Band,
}

/// The length of the shape that a legacy adjust value runs along, compared with the length that
/// the preset measures the same distance by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stretch {
    /// The preset measures the distance along the same length as the grid.
    Same,
    /// The grid runs across the width, and the preset measures by the shorter side (`ss`).
    Width,
    /// The grid runs down the height, and the preset measures by the shorter side (`ss`).
    Height,
}

/// One adjust value of a preset, filled from one legacy adjust value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Guide {
    /// The name of the preset's adjust value (`a:gd/@name`).
    name: &'static str,
    /// The place of the legacy adjust value that it takes, from 0 for `adjustValue`.
    place: usize,
    /// The legacy default of the type, on the grid.
    default: i32,
    measure: Measure,
    stretch: Stretch,
}

const fn guide(name: &'static str, place: usize, default: i32, measure: Measure) -> Guide {
    Guide {
        name,
        place,
        default,
        measure,
        stretch: Stretch::Same,
    }
}

impl Guide {
    /// The same guide, for a legacy value that runs along `stretch`.
    const fn stretched(self, stretch: Stretch) -> Self {
        Self { stretch, ..self }
    }
}

/// The preset of a legacy shape type and its adjust values, in the preset's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LegacyPreset {
    /// The preset's name (`a:prstGeom/@prst`).
    pub(crate) name: &'static str,
    guides: &'static [Guide],
}

const fn preset(name: &'static str, guides: &'static [Guide]) -> LegacyPreset {
    LegacyPreset { name, guides }
}

const RECT: LegacyPreset = preset("rect", &[]);
const CALLOUT_TAIL: &[Guide] = &[
    guide("adj1", 0, 1350, Measure::Center),
    guide("adj2", 1, 25_920, Measure::Center),
];
/// The tail of a callout and its rounded corners, which the legacy type keeps at 3,600 and
/// Word needs in the preset's list of adjust values to open the file.
const ROUNDED_CALLOUT: &[Guide] = &[
    guide("adj1", 0, 1350, Measure::Center),
    guide("adj2", 1, 25_920, Measure::Center),
    guide("adj3", 2, 3600, Measure::Ratio),
];

/// The legacy shape types that Word draws as a preset other than a rectangle.
const PRESETS: &[(u16, LegacyPreset)] = &[
    (
        2,
        preset("roundRect", &[guide("adj", 0, 3600, Measure::Ratio)]),
    ),
    (3, preset("ellipse", &[])),
    (4, preset("diamond", &[])),
    (
        5,
        preset("triangle", &[guide("adj", 0, 10_800, Measure::Ratio)]),
    ),
    (6, preset("rtTriangle", &[])),
    (
        7,
        preset(
            "parallelogram",
            &[guide("adj", 0, 5400, Measure::Ratio).stretched(Stretch::Width)],
        ),
    ),
    (
        8,
        preset(
            "trapezoid",
            &[guide("adj", 0, 5400, Measure::Ratio).stretched(Stretch::Width)],
        ),
    ),
    (
        13,
        preset(
            "rightArrow",
            &[
                guide("adj1", 1, 5400, Measure::Band),
                guide("adj2", 0, 16_200, Measure::End).stretched(Stretch::Width),
            ],
        ),
    ),
    (14, preset("downArrow", &[])),
    (20, preset("line", &[])),
    (32, preset("line", &[])),
    (61, preset("wedgeRectCallout", CALLOUT_TAIL)),
    (62, preset("wedgeRoundRectCallout", ROUNDED_CALLOUT)),
    (63, preset("wedgeEllipseCallout", CALLOUT_TAIL)),
    (
        66,
        preset(
            "leftArrow",
            &[
                guide("adj1", 1, 5400, Measure::Band),
                guide("adj2", 0, 5400, Measure::Ratio).stretched(Stretch::Width),
            ],
        ),
    ),
    (
        67,
        preset(
            "downArrow",
            &[
                guide("adj1", 1, 5400, Measure::Band),
                guide("adj2", 0, 16_200, Measure::End).stretched(Stretch::Height),
            ],
        ),
    ),
    (
        69,
        preset(
            "leftRightArrow",
            &[
                guide("adj1", 1, 5400, Measure::Band),
                guide("adj2", 0, 4320, Measure::Ratio).stretched(Stretch::Width),
            ],
        ),
    ),
    (
        70,
        preset(
            "upDownArrow",
            &[
                guide("adj1", 0, 5400, Measure::Band),
                guide("adj2", 1, 4320, Measure::Ratio).stretched(Stretch::Height),
            ],
        ),
    ),
    (71, preset("irregularSeal1", &[])),
    (72, preset("irregularSeal2", &[])),
    (
        85,
        preset(
            "leftBracket",
            &[guide("adj", 0, 1800, Measure::Ratio).stretched(Stretch::Height)],
        ),
    ),
    (
        86,
        preset(
            "rightBracket",
            &[guide("adj", 0, 1800, Measure::Ratio).stretched(Stretch::Height)],
        ),
    ),
    (
        87,
        preset(
            "leftBrace",
            &[
                guide("adj1", 0, 1800, Measure::Ratio).stretched(Stretch::Height),
                guide("adj2", 1, 10_800, Measure::Ratio),
            ],
        ),
    ),
    (
        88,
        preset(
            "rightBrace",
            &[
                guide("adj1", 0, 1800, Measure::Ratio).stretched(Stretch::Height),
                guide("adj2", 1, 10_800, Measure::Ratio),
            ],
        ),
    ),
    (
        97,
        preset("verticalScroll", &[guide("adj", 0, 2700, Measure::Ratio)]),
    ),
    (
        98,
        preset("horizontalScroll", &[guide("adj", 0, 2700, Measure::Ratio)]),
    ),
    (106, preset("cloudCallout", CALLOUT_TAIL)),
    (109, preset("flowChartProcess", &[])),
    (110, preset("flowChartDecision", &[])),
    (111, preset("flowChartInputOutput", &[])),
    (112, preset("flowChartPredefinedProcess", &[])),
    (113, preset("flowChartInternalStorage", &[])),
    (114, preset("flowChartDocument", &[])),
    (115, preset("flowChartMultidocument", &[])),
    (116, preset("flowChartTerminator", &[])),
    (117, preset("flowChartPreparation", &[])),
    (118, preset("flowChartManualInput", &[])),
    (119, preset("flowChartManualOperation", &[])),
    (120, preset("flowChartConnector", &[])),
    (121, preset("flowChartPunchedCard", &[])),
    (122, preset("flowChartPunchedTape", &[])),
    (123, preset("flowChartSummingJunction", &[])),
    (124, preset("flowChartOr", &[])),
    (125, preset("flowChartCollate", &[])),
    (126, preset("flowChartSort", &[])),
    (127, preset("flowChartExtract", &[])),
    (128, preset("flowChartMerge", &[])),
    (129, preset("flowChartOfflineStorage", &[])),
    (130, preset("flowChartOnlineStorage", &[])),
    (131, preset("flowChartMagneticTape", &[])),
    (132, preset("flowChartMagneticDisk", &[])),
    (133, preset("flowChartMagneticDrum", &[])),
    (134, preset("flowChartDisplay", &[])),
    (135, preset("flowChartDelay", &[])),
    (
        176,
        preset("roundRect", &[guide("adj", 0, 2700, Measure::Ratio)]),
    ),
    (177, preset("flowChartOffpageConnector", &[])),
    (
        185,
        preset("bracketPair", &[guide("adj", 0, 3600, Measure::Ratio)]),
    ),
    (
        186,
        preset("bracePair", &[guide("adj", 0, 1800, Measure::Ratio)]),
    ),
];

/// The preset that Word draws for the legacy shape type `shape_type`: a rectangle for a type
/// without one of its own.
pub(crate) fn legacy_preset(shape_type: u16) -> LegacyPreset {
    PRESETS
        .iter()
        .find(|(kind, _)| *kind == shape_type)
        .map_or(RECT, |(_, preset)| *preset)
}

impl LegacyPreset {
    /// The preset's adjust values for a shape of `(width, height)` whose legacy adjust values
    /// are `adjusts`, from `adjustValue`, as (name, value in 100,000ths of the preset's measure).
    fn adjust_values(
        self,
        adjusts: &[Option<i32>],
        (width, height): (u64, u64),
    ) -> impl Iterator<Item = (&'static str, i64)> {
        let shorter = width.min(height);
        self.guides.iter().map(move |guide| {
            let legacy = i64::from(
                adjusts
                    .get(guide.place)
                    .copied()
                    .flatten()
                    .unwrap_or(guide.default),
            );
            let part = match guide.measure {
                Measure::Ratio => legacy,
                Measure::Center => legacy - GRID / 2,
                Measure::End => GRID - legacy,
                Measure::Band => GRID - 2 * legacy,
            };
            let (length, by) = match guide.stretch {
                Stretch::Width if shorter > 0 => (width, shorter),
                Stretch::Height if shorter > 0 => (height, shorter),
                Stretch::Same | Stretch::Width | Stretch::Height => (1, 1),
            };
            let value = rounded_ratio(
                i128::from(part) * i128::from(PRESET_WHOLE) * i128::from(length),
                i128::from(GRID) * i128::from(by),
            );
            (guide.name, value)
        })
    }

    /// Writes the preset geometry (`a:prstGeom`) of a shape of `size` (width, height) whose
    /// legacy adjust values are `adjusts` to `xml`.
    pub(crate) fn write_geometry(
        self,
        xml: &mut String,
        adjusts: &[Option<i32>],
        size: (u64, u64),
    ) {
        let _ = write!(xml, "<a:prstGeom prst=\"{}\">", self.name);
        if self.guides.is_empty() {
            xml.push_str("<a:avLst/>");
        } else {
            xml.push_str("<a:avLst>");
            for (name, value) in self.adjust_values(adjusts, size) {
                let _ = write!(xml, "<a:gd name=\"{name}\" fmla=\"val {value}\"/>");
            }
            xml.push_str("</a:avLst>");
        }
        xml.push_str("</a:prstGeom>");
    }
}

/// `numerator / denominator` rounded to the nearest whole number, halves away from zero, for a
/// positive `denominator`, held to the range of `i64`.
fn rounded_ratio(numerator: i128, denominator: i128) -> i64 {
    let half = denominator / 2;
    let ratio = if numerator >= 0 {
        (numerator + half) / denominator
    } else {
        -((-numerator + half) / denominator)
    };
    i64::try_from(ratio).unwrap_or(if ratio < 0 { i64::MIN } else { i64::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width and height of a square shape, which no stretch changes.
    const SQUARE: (u64, u64) = (914_400, 914_400);
    /// The width and height of a shape 1.6 times as wide as high.
    const WIDE: (u64, u64) = (1_463_040, 914_400);

    fn sized_geometry(shape_type: u16, adjusts: &[Option<i32>], size: (u64, u64)) -> String {
        let mut xml = String::new();
        legacy_preset(shape_type).write_geometry(&mut xml, adjusts, size);
        xml
    }

    fn geometry(shape_type: u16, adjusts: &[Option<i32>]) -> String {
        sized_geometry(shape_type, adjusts, SQUARE)
    }

    #[test]
    fn a_type_without_a_preset_of_its_own_is_a_rectangle() {
        assert_eq!(
            geometry(1, &[]),
            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#
        );
        assert_eq!(
            geometry(201, &[]),
            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#
        );
    }

    #[test]
    fn a_shape_without_adjust_values_takes_the_legacy_defaults() {
        assert_eq!(
            geometry(61, &[]),
            concat!(
                r#"<a:prstGeom prst="wedgeRectCallout"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val -43750"/><a:gd name="adj2" fmla="val 70000"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
        assert_eq!(
            geometry(13, &[]),
            concat!(
                r#"<a:prstGeom prst="rightArrow"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val 50000"/><a:gd name="adj2" fmla="val 25000"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
    }

    #[test]
    fn the_rounded_callout_names_every_adjust_value_of_its_preset() {
        assert_eq!(
            geometry(62, &[]),
            concat!(
                r#"<a:prstGeom prst="wedgeRoundRectCallout"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val -43750"/><a:gd name="adj2" fmla="val 70000"/>"#,
                r#"<a:gd name="adj3" fmla="val 16667"/></a:avLst></a:prstGeom>"#
            )
        );
    }

    #[test]
    fn the_rounded_process_box_is_a_rounded_rectangle_of_an_eighth() {
        assert_eq!(
            geometry(176, &[]),
            concat!(
                r#"<a:prstGeom prst="roundRect"><a:avLst>"#,
                r#"<a:gd name="adj" fmla="val 12500"/></a:avLst></a:prstGeom>"#
            )
        );
    }

    #[test]
    fn set_adjust_values_take_the_measure_of_their_guide() {
        assert_eq!(
            geometry(2, &[Some(10_800)]),
            concat!(
                r#"<a:prstGeom prst="roundRect"><a:avLst>"#,
                r#"<a:gd name="adj" fmla="val 50000"/></a:avLst></a:prstGeom>"#
            )
        );
        assert_eq!(
            geometry(61, &[Some(-5608), Some(24_004)]),
            concat!(
                r#"<a:prstGeom prst="wedgeRectCallout"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val -75963"/><a:gd name="adj2" fmla="val 61130"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
        assert_eq!(
            geometry(13, &[Some(12_000), None]),
            concat!(
                r#"<a:prstGeom prst="rightArrow"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val 50000"/><a:gd name="adj2" fmla="val 44444"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
    }

    #[test]
    fn a_value_along_a_stretched_grid_takes_the_ratio_to_the_shorter_side() {
        assert_eq!(
            sized_geometry(13, &[], WIDE),
            concat!(
                r#"<a:prstGeom prst="rightArrow"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val 50000"/><a:gd name="adj2" fmla="val 40000"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
        assert_eq!(
            sized_geometry(67, &[], WIDE),
            concat!(
                r#"<a:prstGeom prst="downArrow"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val 50000"/><a:gd name="adj2" fmla="val 25000"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
        assert_eq!(
            sized_geometry(67, &[], (WIDE.1, WIDE.0)),
            concat!(
                r#"<a:prstGeom prst="downArrow"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val 50000"/><a:gd name="adj2" fmla="val 40000"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
        assert_eq!(
            sized_geometry(87, &[], (WIDE.1, WIDE.0)),
            concat!(
                r#"<a:prstGeom prst="leftBrace"><a:avLst>"#,
                r#"<a:gd name="adj1" fmla="val 13333"/><a:gd name="adj2" fmla="val 50000"/>"#,
                "</a:avLst></a:prstGeom>"
            )
        );
    }

    #[test]
    fn a_shape_without_size_keeps_the_values_of_the_grid() {
        assert_eq!(
            sized_geometry(7, &[], (0, 914_400)),
            concat!(
                r#"<a:prstGeom prst="parallelogram"><a:avLst>"#,
                r#"<a:gd name="adj" fmla="val 25000"/></a:avLst></a:prstGeom>"#
            )
        );
    }

    #[test]
    fn halves_round_away_from_zero() {
        assert_eq!(rounded_ratio(5, 2), 3);
        assert_eq!(rounded_ratio(-5, 2), -3);
        assert_eq!(rounded_ratio(4, 3), 1);
    }
}

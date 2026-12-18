//! Pie-of-pie and bar-of-pie charts (`c:ofPieChart`, ECMA-376 Part 1, 21.2.2.126): splits a
//! single pie series into a primary pie (with an aggregated "Other" wedge centered at 3 o'clock)
//! and a secondary pie (`ofPieType="pie"`) or stacked bar (`ofPieType="bar"`), optionally linked
//! by two `<c:serLines>` connectors.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_units::Length;
use f_office_units::scale::TENTHS;
use f_office_warnings::Warnings;
use f_office_xml::{Document, NodeId};

use super::pie::{
    PIE_LABEL_POSITIONS, PieGroup, RadialFrame, label_place, pie_slice_fills, radial_part,
    style_slice_outline,
};
use super::{
    ChartGroup, ChartModel, ChartReason, Decimal, DrawingMlWarning, Group, LineExtraMarkup, Look,
    Part, PieLabelPlace, PlotRules, Series, SeriesFill, SliceFill, SliceOutline, StylePalette,
    StyleRow, chart_style_modes, read_value, style_color_for, style_outline_color, value,
};
use crate::ns::C;
use crate::params::{
    CHART_LARGEST_GAP, CHART_OF_PIE_FALLBACK_OTHER, CHART_OF_PIE_GAP_WIDTH,
    CHART_OF_PIE_SECOND_SIZE, CHART_OF_PIE_SECOND_SIZE_BOUNDS,
};
use crate::reader::PartReader;

/// Secondary shape of an `<c:ofPieChart>` (`c:ofPieType`, ECMA-376 Part 1, 21.2.2.127).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OfPieType {
    /// Secondary pie circle (`val="pie"`, default).
    #[default]
    Pie,
    /// Secondary stacked vertical bar (`val="bar"`).
    Bar,
}

/// How `<c:ofPieChart>` partitions the series points between the primary pie and the secondary
/// pie or bar (`c:splitType`, `c:splitPos`, `c:custSplit`, ECMA-376 Part 1, 21.2.2.198).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OfPieSplit {
    /// Default Word split (`splitType="auto"` or omitted): last `count / 3` points.
    #[default]
    Auto,
    /// Last `n` points (`splitType="pos"`).
    Pos(usize),
    /// Every point whose magnitude is strictly below `threshold` (`splitType="val"`).
    Val(Decimal),
    /// Every point whose share of the total is strictly below `percent`% (`splitType="percent"`).
    Percent(Decimal),
    /// Explicit 0-based point indices listed in `<c:custSplit><c:secondPiePt val="..."/>`
    /// (`splitType="cust"`).
    Cust(Vec<usize>),
}

/// Resolved pie-of-pie or bar-of-pie group stored inside [`ChartGroup::OfPie`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfPieGroup {
    /// Pie-of-pie or bar-of-pie.
    pub of_type: OfPieType,
    /// Partition rule between primary and secondary shapes.
    pub split: OfPieSplit,
    /// Gap width percent (`c:gapWidth`, default `100`).
    pub gap_width: i64,
    /// Secondary pie radius / bar width percent of primary radius (`c:secondPieSize`, default `75`).
    pub second_pie_size: i64,
    /// Connector lines (`c:serLines`) when present in XML, `None` when omitted.
    pub ser_lines: Option<ShapeLook>,
    /// Per-point slice fills in original point order.
    pub fills: Vec<SliceFill>,
    /// Per-point slice outlines in original point order.
    pub outlines: Vec<Option<SliceOutline>>,
    /// Fill for the aggregated "Other" slice on the primary pie.
    pub other_fill: SliceFill,
    /// Outline for the aggregated "Other" slice on the primary pie.
    pub other_outline: Option<SliceOutline>,
    /// Data label placement for slices.
    pub labels: PieLabelPlace,
}

/// Raw `<c:ofPieChart>` markup before resolving into [`OfPieGroup`].
pub(super) struct OfPieMarkup {
    of_type: OfPieType,
    split: OfPieSplit,
    gap_width: i64,
    second_pie_size: i64,
    ser_lines: Option<LineExtraMarkup>,
    ser_lines_written_sppr: bool,
    pie: PieGroup,
}

impl OfPieMarkup {
    /// Reads `<c:ofPieChart>` from `node`.
    pub(super) fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let of_type = match value(doc, node, "ofPieType") {
            Some("bar") => OfPieType::Bar,
            _ => OfPieType::Pie,
        };
        let gap_width = read_value(reader, node, "gapWidth", f_office_drawingml::chart_percent)
            .filter(|&v| (0..=CHART_LARGEST_GAP).contains(&v))
            .unwrap_or(CHART_OF_PIE_GAP_WIDTH);
        let (min_sec, max_sec) = CHART_OF_PIE_SECOND_SIZE_BOUNDS;
        let second_pie_size = read_value(
            reader,
            node,
            "secondPieSize",
            f_office_drawingml::chart_percent,
        )
        .filter(|&v| (min_sec..=max_sec).contains(&v))
        .unwrap_or(CHART_OF_PIE_SECOND_SIZE);
        let split = read_split(doc, node);
        let ser_lines_node = doc.child(node, C, "serLines");
        let ser_lines_written_sppr =
            ser_lines_node.is_some_and(|n| doc.child(n, C, "spPr").is_some());
        let ser_lines = ser_lines_node.map(|n| LineExtraMarkup::read(doc, n));
        let pie = PieGroup::read(reader, node, (series, group_labels), None);
        Self {
            of_type,
            split,
            gap_width,
            second_pie_size,
            ser_lines,
            ser_lines_written_sppr,
            pie,
        }
    }
}

fn read_split(doc: &Document, node: NodeId) -> OfPieSplit {
    let split_type = value(doc, node, "splitType");
    let split_pos_str = value(doc, node, "splitPos");
    match split_type {
        Some("pos") => {
            let n = split_pos_str
                .and_then(Decimal::parse)
                .map_or(0, rounded_non_negative_usize);
            OfPieSplit::Pos(n)
        }
        Some("val") => {
            let d = split_pos_str
                .and_then(Decimal::parse)
                .unwrap_or(Decimal::ZERO);
            OfPieSplit::Val(d)
        }
        Some("percent") => {
            let d = split_pos_str
                .and_then(Decimal::parse)
                .unwrap_or(Decimal::ZERO);
            OfPieSplit::Percent(d)
        }
        Some("cust") => {
            let indices = doc.child(node, C, "custSplit").map_or_else(Vec::new, |cs| {
                doc.child_elements(cs)
                    .filter(|&c| doc.is(c, C, "secondPiePt"))
                    .filter_map(|c| {
                        doc.attribute(c, None, "val")
                            .and_then(|v| v.parse::<usize>().ok())
                    })
                    .collect()
            });
            OfPieSplit::Cust(indices)
        }
        _ => OfPieSplit::Auto,
    }
}

fn rounded_non_negative_usize(d: Decimal) -> usize {
    if d.digits <= 0 {
        return 0;
    }
    let ten = i128::from(TENTHS);
    let val = if d.exponent >= 0 {
        u32::try_from(d.exponent)
            .ok()
            .and_then(|e| ten.checked_pow(e))
            .and_then(|p| i128::from(d.digits).checked_mul(p))
            .unwrap_or(0)
    } else {
        u32::try_from(-d.exponent)
            .ok()
            .and_then(|e| ten.checked_pow(e))
            .map_or(0, |p| {
                f_office_units::fixed::rounded(i128::from(d.digits), p)
            })
    };
    usize::try_from(val.max(0)).unwrap_or(0)
}

/// Resolves a chart whose single group is `<c:ofPieChart>` into a drawn [`Part`].
pub(super) fn part(
    doc: &Document,
    chart: ChartModel,
    rules: PlotRules,
) -> Result<Look<Part>, ChartReason> {
    let ChartModel {
        groups,
        legend,
        title,
        plot_layout,
        data_table,
        blanks,
        area,
        text,
        style,
        ..
    } = chart;
    let Some(Group::OfPie(of_pie)) = groups.into_iter().next() else {
        return Err(ChartReason::OtherGroup);
    };
    if !rules.draws_pies() || !rules.draws_style_look() {
        return Err(ChartReason::OtherGroup);
    }
    let (_, _, palette, style_row, line_mode) = chart_style_modes(style, rules);
    let style_look = palette.is_some();
    let uniform_colors = of_pie.pie.uniform_colors;
    let series_count = of_pie.pie.series.len();
    let first = of_pie
        .pie
        .series
        .into_iter()
        .next()
        .ok_or(ChartReason::NoSeries)?;
    let label_place = label_place(&first.labels, of_pie.pie.label_position)?;
    let mut warnings = Warnings::new();
    let values = first.values.drawn((true, false, blanks), rules)?;
    let point_count = values.len();
    let slice_style = of_pie_slice_style(palette, uniform_colors, series_count);
    let shadows = super::series_shadows(vec![super::SeriesShadows::of(
        first.shadow.clone(),
        &of_pie.pie.point_fills,
    )]);
    let fills = pie_slice_fills(
        (first.fill, first.gradient),
        of_pie.pie.point_fills,
        (point_count, slice_style, rules.draws_style_look()),
        &mut warnings,
    )?;
    let (other_fill, outlines, other_outline, ser_lines) = resolve_of_pie_looks(
        doc,
        (&fills, of_pie.pie.outlines, of_pie.ser_lines),
        (
            palette,
            style_row,
            uniform_colors,
            series_count,
            point_count,
            of_pie.ser_lines_written_sppr,
        ),
        &mut warnings,
    )?;
    let labels = first.labels.drawn(
        (&PIE_LABEL_POSITIONS, true, false, true, rules),
        &text,
        &mut warnings,
    );
    let series_fill = match fills.first().ok_or(ChartReason::NoSeries)? {
        SliceFill::Color(color) => SeriesFill::Color(color.clone()),
        SliceFill::Gradient(gradient) => SeriesFill::Gradient(gradient.clone()),
    };
    let series = vec![Series {
        fill: series_fill,
        values,
        name: first.name,
        labels,
    }];
    let group = ChartGroup::OfPie(Box::new(OfPieGroup {
        of_type: of_pie.of_type,
        split: of_pie.split,
        gap_width: of_pie.gap_width,
        second_pie_size: of_pie.second_pie_size,
        ser_lines,
        fills,
        outlines,
        other_fill,
        other_outline,
        labels: label_place,
    }));
    let frame = RadialFrame {
        legend,
        title,
        plot_layout,
        data_table: data_table.is_some(),
        area,
        text,
    };
    radial_part(
        doc,
        frame,
        (series, Vec::new(), shadows, Some(first.categories), group),
        (style_look, line_mode, rules),
        warnings,
    )
}

fn of_pie_slice_style(
    palette: Option<StylePalette>,
    uniform_colors: bool,
    series_count: usize,
) -> super::pie::SliceStyle {
    match palette {
        None => super::pie::SliceStyle::Unstyled,
        Some(p) if uniform_colors => super::pie::SliceStyle::BySeries {
            palette: p,
            index: 0,
            count: series_count,
        },
        Some(p) => super::pie::SliceStyle::ByPoint(p),
    }
}

#[expect(
    clippy::type_complexity,
    reason = "private helper returning the four resolved ofPieChart look components"
)]
fn resolve_of_pie_looks(
    doc: &Document,
    (fills, written_outlines, ser_lines_markup): (
        &[SliceFill],
        super::pie::WrittenOutlines,
        Option<LineExtraMarkup>,
    ),
    (palette, style_row, uniform_colors, series_count, point_count, written_sppr): (
        Option<StylePalette>,
        StyleRow,
        bool,
        usize,
        usize,
        bool,
    ),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<
    (
        SliceFill,
        Vec<Option<SliceOutline>>,
        Option<SliceOutline>,
        Option<ShapeLook>,
    ),
    ChartReason,
> {
    let other_fill = palette
        .and_then(|p| {
            let (slot, total) = if uniform_colors {
                (0, series_count)
            } else {
                (point_count, point_count)
            };
            style_color_for(p, slot, total)
        })
        .map_or_else(
            || {
                fills.last().cloned().unwrap_or_else(|| {
                    SliceFill::Color(DrawColor::rgb(CHART_OF_PIE_FALLBACK_OTHER))
                })
            },
            SliceFill::Color,
        );
    let outline_for = |index: usize| {
        let palette = palette?;
        let (slot, total) = if uniform_colors {
            (0, series_count)
        } else {
            (index, point_count)
        };
        style_outline_color(style_row, palette, slot, total).map(style_slice_outline)
    };
    let outlines = written_outlines.slices(point_count, outline_for);
    let other_outline = outline_for(point_count);
    let ser_lines = match ser_lines_markup {
        None => None,
        Some(markup) if written_sppr => Some(markup.resolve(doc, warnings)?),
        Some(_) => Some(ShapeLook::plain(
            Geometry::Line,
            None,
            Some((
                f_office_paint::Rgb::BLACK,
                Length::from_units(Length::UNITS_PER_POINT / 2),
            )),
        )),
    };
    Ok((other_fill, outlines, other_outline, ser_lines))
}

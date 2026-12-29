//! The pie and doughnut charts of a chart part (`c:pieChart`, ECMA-376 Part 1, 21.2.2.141;
//! `c:pie3DChart`, 21.2.2.140; `c:doughnutChart`, 21.2.2.50): a radial group as the part writes
//! it, and the drawn case that a target whose plot rules draw pies or doughnuts
//! ([`PlotRules::draws_pies`], [`PlotRules::draws_pies_3d`], [`PlotRules::doughnut_group`]) draws
//! of it.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::effect::{OuterShadow, ShapeBevel};
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_units::scale::{DEGREE, FULL_TURN, PERCENT, QUARTER_TURN};
use f_office_warnings::{Warned, Warnings};
use f_office_xml::{Document, NodeId};

use super::{
    AxisTitles, BarPointFill, ChartGroup, ChartModel, ChartReason, ChartSeries, Columns,
    DataLabelPosition, DrawingMlWarning, DrawnLines, ElementLook, FILLS, Flag, Group, LabelMarkup,
    LeaderLines, LineJoin, Look, Part, PatternFill, PieLabelPlace, PlotRules, PointEffect, Series,
    SeriesAutoFills, SeriesBevels, SeriesDash, SeriesEffects, SeriesFill, SetScale, SliceFill,
    SliceOutline, StyleLineMode, StylePalette, StyleRow, apply_dark_text_defaults, categories_of,
    category_names, chart_style_modes, drawn_legend, drawn_title, plot_place, read_value,
    style_color_for, style_outline_color,
};
use crate::ns::{A, C};
use crate::params::{
    CHART_HEIGHT_PERCENTS, CHART_VIEW_DEFAULT_PERSPECTIVE, CHART_VIEW_DEFAULT_TILT,
    CHART_VIEW_LARGEST_PERSPECTIVE,
};
use crate::reader::PartReader;

/// A pie group (`c:pieChart` or `c:pie3DChart`) as the part writes it.
pub(super) struct PieGroup {
    /// Where the first slice starts, in degrees clockwise from the top: `c:firstSliceAng` of a
    /// 2-D pie, the view's turn of a 3-D pie, 0 when it does not read.
    first_angle: i64,
    /// The view of a 3-D pie, `None` for a 2-D pie.
    view: Option<PieView>,
    /// The series (`c:ser`), in their order; a pie draws the first.
    pub(super) series: Vec<ChartSeries>,
    /// Whether the group writes that the colors of its points do not vary (`c:varyColors` of
    /// `0` or `false`), so that each slice has its series' color.
    pub(super) uniform_colors: bool,
    /// The fill that each point of the first series sets for itself.
    pub(super) point_fills: Vec<PointFill>,
    /// The pull-out of the first series (`c:explosion` on `c:ser`), in percent of the radius,
    /// `0` when it does not read.
    series_explosion: u32,
    /// The own pull-out of each point of the first series (`c:explosion` on `c:dPt`), in percent
    /// of the radius, by its index; a point's own `0` overrides the series' pull-out.
    point_explosions: Vec<(usize, u32)>,
    /// The outlines that the first series and its points write.
    pub(super) outlines: WrittenOutlines,
    /// Where the first series' data labels stand.
    pub(super) label_position: DataLabelPosition,
    /// The leader lines that the first series' data labels show, with the warnings of reading
    /// their look, or `None` when they show none.
    leader_lines: Option<Look<LeaderLines>>,
}

/// What a pie or doughnut series or point's `<c:spPr>` says about its slice outline.
#[derive(Clone, Default)]
enum WrittenSliceLine {
    /// No `<a:ln>` element: inherit the chart style's automatic outline (if any).
    #[default]
    Inherit,
    /// Explicit `<a:ln><a:noFill/></a:ln>`: suppress any inherited outline.
    Hidden,
    /// Explicit `<a:ln>` without `<a:noFill/>`: draw this outline.
    Drawn(Box<SliceOutline>),
}

/// The outlines that a series of a pie and its points write in their shape properties
/// (`c:spPr`).
#[derive(Default)]
pub(super) struct WrittenOutlines {
    /// The series' own outline state.
    series: WrittenSliceLine,
    /// Those of the points that write shape properties of their own, by their index.
    points: Vec<(usize, WrittenSliceLine)>,
}

impl WrittenOutlines {
    /// The outline of each of `count` slices: its point's own when the point writes shape
    /// properties, else the series', falling back to `style_outline(index)` when the winning
    /// `<c:spPr>` writes no `<a:ln>`.
    pub(super) fn slices(
        mut self,
        count: usize,
        style_outline: impl Fn(usize) -> Option<SliceOutline>,
    ) -> Vec<Option<SliceOutline>> {
        (0..count)
            .map(|index| {
                let state = match self.points.iter().position(|(at, _)| *at == index) {
                    Some(found) => self.points.swap_remove(found).1,
                    None => self.series.clone(),
                };
                match state {
                    WrittenSliceLine::Drawn(outline) => Some(*outline),
                    WrittenSliceLine::Hidden => None,
                    WrittenSliceLine::Inherit => style_outline(index),
                }
            })
            .collect()
    }
}

/// Builds a style-row automatic [`SliceOutline`] in `color` using theme `lnStyleLst[0]`.
pub(super) fn style_slice_outline(color: DrawColor) -> SliceOutline {
    SliceOutline {
        look: ShapeLook::in_line_style(Geometry::Line, None, (color, 1)),
        join: LineJoin::Unwritten,
        dashed: false,
        solid_fill: true,
    }
}

/// The outline that the shape properties `props` write: their line (`a:ln`), read as a line's,
/// with its join; [`WrittenSliceLine::Inherit`] when they write no line, and
/// [`WrittenSliceLine::Hidden`] when they write `<a:ln><a:noFill/></a:ln>`. The warnings of the
/// reading are left out: the reader of the slice's fill reads the same properties and warns of
/// what they hold, and an outline that F-Office does not draw warns where the layout leaves it
/// out.
fn outline_of(doc: &f_office_xml::Document, props: NodeId) -> WrittenSliceLine {
    let Some(ln) = doc.child(props, A, "ln") else {
        return WrittenSliceLine::Inherit;
    };
    if doc.child(ln, A, "noFill").is_some() {
        return WrittenSliceLine::Hidden;
    }
    WrittenSliceLine::Drawn(Box::new(SliceOutline {
        look: ShapeLook::read_line(doc, Some(props), &mut Warnings::new()),
        join: if doc.child(ln, A, "round").is_some() {
            LineJoin::Round
        } else if doc.child(ln, A, "miter").is_some() {
            LineJoin::Miter
        } else if doc.child(ln, A, "bevel").is_some() {
            LineJoin::Bevel
        } else {
            LineJoin::Unwritten
        },
        dashed: doc.child(ln, A, "custDash").is_some()
            || doc
                .child(ln, A, "prstDash")
                .and_then(|dash| doc.attribute(dash, None, "val"))
                .is_some_and(|val| val != "solid"),
        solid_fill: doc.child(ln, A, "solidFill").is_some(),
    }))
}

/// The view of a 3-D pie (`c:view3D` of the chart, ECMA-376 Part 1, 21.2.2.228).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PieView {
    /// How far the view looks down onto the pie, in degrees from its side (`c:rotX`), 0 when
    /// it does not read.
    pub(crate) tilt: i64,
    /// The view's vertical field of view, in whole degrees (`c:perspective / 2`, integer division
    /// matching Word's truncation of odd perspectives), [`CHART_VIEW_DEFAULT_PERSPECTIVE`]` / 2`
    /// when it does not read.
    pub(crate) field_of_view: i64,
    /// The pie's cylinder thickness as a percentage of the default 3-D pie thickness
    /// (`c:hPercent`, `5..=500`), `100` when it does not read.
    pub(crate) height_percent: i64,
}

/// The largest tilt of a view (`ST_RotX`, ECMA-376 Part 1, 21.2.3.38): a quarter turn.
const LARGEST_TILT: i64 = QUARTER_TURN / DEGREE;

impl PieView {
    /// Reads the view `node` of a 3-D pie, or ECMA-376 defaults (`rotX = 15`, `perspective = 30`,
    /// `hPercent = 100`) when `c:view3D` is omitted, with its turn (`c:rotY`), 0 when it does not
    /// read. When `c:view3D` is present with `c:rAngAx` on, Word ignores `c:perspective="0"` and
    /// uses the default perspective.
    fn read(reader: &mut PartReader, node: Option<NodeId>) -> (Self, i64) {
        let Some(view) = node else {
            return (
                Self {
                    tilt: CHART_VIEW_DEFAULT_TILT,
                    field_of_view: CHART_VIEW_DEFAULT_PERSPECTIVE / 2,
                    height_percent: PERCENT,
                },
                0,
            );
        };
        let right_angles = Flag::of(reader.doc, view, "rAngAx").is_on();
        let mut value = |name: &str, largest: i64| {
            read_value(reader, view, name, |v| {
                v.parse::<i64>().ok().filter(|a| (0..=largest).contains(a))
            })
        };
        let tilt = value("rotX", LARGEST_TILT).unwrap_or(0);
        let turn = value("rotY", LARGEST_ANGLE).unwrap_or(0);
        let perspective = if right_angles {
            CHART_VIEW_DEFAULT_PERSPECTIVE
        } else {
            value("perspective", CHART_VIEW_LARGEST_PERSPECTIVE)
                .unwrap_or(CHART_VIEW_DEFAULT_PERSPECTIVE)
        };
        let height_percent =
            read_value(reader, view, "hPercent", f_office_drawingml::chart_percent)
                .filter(|h| (CHART_HEIGHT_PERCENTS.0..=CHART_HEIGHT_PERCENTS.1).contains(h))
                .unwrap_or(PERCENT);
        let field_of_view = perspective / 2;
        (
            Self {
                tilt,
                field_of_view,
                height_percent,
            },
            turn,
        )
    }
}

/// The fill that a point of a series sets for itself (`c:dPt`).
pub(super) struct PointFill {
    /// The point's index (`c:idx`).
    pub(super) index: usize,
    /// Its solid fill (`a:solidFill` of its `c:spPr`).
    fill: Look<Option<DrawColor>>,
    /// Its linear gradient fill (`a:gradFill` with `a:lin` of its `c:spPr`), when it has no solid
    /// fill.
    gradient: Option<LinearGradient>,
    /// Its preset pattern fill (`a:pattFill` of its `c:spPr`), when it has no solid fill.
    pattern: Option<PatternFill>,
    /// Whether its properties name a fill of any kind, such as `a:solidFill`, `a:gradFill` or
    /// `a:noFill`; a slice whose point and series name none takes its chart style's color.
    pub(super) written: bool,
    /// Whether its properties explicitly set `a:noFill`.
    no_fill: bool,
    /// The outer shadow that its properties give it.
    pub(super) shadow: PointEffect<OuterShadow>,
    /// The 2-D shape bevel override that its properties give it.
    pub(super) bevel: PointEffect<ShapeBevel>,
}

/// The largest first slice angle in degrees (`ST_FirstSliceAng`, ECMA-376 Part 1, 21.2.3.15):
/// a full turn.
const LARGEST_ANGLE: i64 = FULL_TURN / DEGREE;

impl PieGroup {
    /// Reads the pie group `node`, whose series are `series` and whose data labels are
    /// `group_labels`; a 3-D pie (`c:pie3DChart`) with its chart's view `view`.
    pub(super) fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
        view: Option<NodeId>,
    ) -> Self {
        let (first_angle, view) = if reader.doc.is(node, C, "pie3DChart") {
            let (view, turn) = PieView::read(reader, view);
            (turn, Some(view))
        } else {
            let first_angle = read_value(reader, node, "firstSliceAng", |v| {
                v.parse::<i64>()
                    .ok()
                    .filter(|a| (0..=LARGEST_ANGLE).contains(a))
            })
            .unwrap_or(0);
            (first_angle, None)
        };
        let points = series
            .first()
            .map_or_else(PiePoints::default, |&ser| points_of(reader, ser));
        let doc = reader.doc;
        let uniform_colors = Flag::of(doc, node, "varyColors") == Flag::Off;
        let first_labels = series
            .first()
            .and_then(|&ser| doc.child(ser, C, "dLbls").or(group_labels));
        let label_position = first_labels.map_or(DataLabelPosition::Default, |labels| {
            DataLabelPosition::for_pie(doc, labels)
        });
        let leader_lines = first_labels.and_then(|labels| leader_lines_of(reader, labels));
        let series = series
            .into_iter()
            .map(|ser| {
                ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val")
            })
            .collect();
        Self {
            first_angle,
            view,
            series,
            uniform_colors,
            point_fills: points.fills,
            series_explosion: points.series_explosion,
            point_explosions: points.point_explosions,
            outlines: points.outlines,
            label_position,
            leader_lines,
        }
    }
}

/// The leader lines that the data labels `labels` (`c:dLbls`) show: `None` when their flag
/// (`c:showLeaderLines`) is off, or missing and read as off as the target reads a chart flag that
/// the part does not write; else the line of their shape properties (`c:leaderLines/c:spPr/a:ln`)
/// with its preset dash, or none when the part writes no line, with the warnings of reading it.
fn leader_lines_of(reader: &PartReader, labels: NodeId) -> Option<Look<LeaderLines>> {
    let doc = reader.doc;
    if !Flag::of(doc, labels, "showLeaderLines").reads_on(reader.missing_chart_flags(), false) {
        return None;
    }
    Some(leader_look(reader, doc.child(labels, C, "leaderLines")))
}

/// The look of leader lines whose element is `lines` (`c:leaderLines` or `c15:leaderLines`): the
/// line of its shape properties (`c:spPr/a:ln`) with its preset dash, or none when it writes no
/// line, with the warnings of reading it.
pub(super) fn leader_look(reader: &PartReader, lines: Option<NodeId>) -> Look<LeaderLines> {
    let doc = reader.doc;
    let props = lines.and_then(|lines| doc.child(lines, C, "spPr"));
    let mut warnings = Warnings::new();
    let lines = match props.and_then(|props| Some((props, doc.child(props, A, "ln")?))) {
        Some((props, ln)) => LeaderLines {
            look: Some(ShapeLook::read_line(doc, Some(props), &mut warnings)),
            dash: match SeriesDash::read(doc, ln) {
                SeriesDash::Preset(dash) => Some(dash),
                SeriesDash::Solid | SeriesDash::Other => None,
            },
        },
        None => LeaderLines {
            look: None,
            dash: None,
        },
    };
    Warned::new(lines, warnings)
}

impl PieGroup {
    /// Whether a target whose plot rules are `rules` draws this pie: a 2-D pie where it draws
    /// pies, a 3-D pie where it draws them, seen from above and with a field of view.
    fn drawn(&self, rules: PlotRules) -> bool {
        match self.view {
            None => rules.draws_pies(),
            Some(view) => rules.draws_pies_3d() && view.tilt > 0,
        }
    }

    /// The style color that a slice without a fill takes, in a chart that takes the style look
    /// (`style_look`): none when the first series names a fill, else by the series' place when
    /// the colors of the points do not vary, and else by the slice's place.
    pub(super) fn slice_style(&self, palette: Option<StylePalette>) -> SliceStyle {
        let named = self.series.first().is_some_and(|first| first.fill_written);
        match palette {
            None => SliceStyle::Unstyled,
            Some(_) if named => SliceStyle::Unstyled,
            Some(palette) if self.uniform_colors => SliceStyle::BySeries {
                palette,
                index: 0,
                count: self.series.len(),
            },
            Some(palette) => SliceStyle::ByPoint(palette),
        }
    }

    /// Resolves the first series of a pie or of-pie group into its drawn series, slice fills,
    /// slice outlines, shadows, categories, and label placement.
    pub(super) fn resolve_first_series(
        self,
        (palette, style_row): (Option<StylePalette>, StyleRow),
        (blanks, rules): (super::BlankPoints, PlotRules),
        text: &super::ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<ResolvedPieSeries, ChartReason> {
        let slice_style = self.slice_style(palette);
        let uniform_colors = self.uniform_colors;
        let series_count = self.series.len();
        let first = self
            .series
            .into_iter()
            .next()
            .ok_or(ChartReason::NoSeries)?;
        let label_place = label_place(&first.labels, self.label_position)?;
        let values = first.values.drawn((true, false, blanks), rules)?;
        let slice_count = values.len();
        let shadows = super::series_effects(vec![SeriesEffects::from_points(
            first.shadow.clone(),
            &self.point_fills,
            |p| p.index,
            |p| &p.shadow,
        )]);
        let bevels = super::series_effects(vec![SeriesEffects::from_points(
            first.bevel.clone(),
            &self.point_fills,
            |p| p.index,
            |p| &p.bevel,
        )]);
        let auto_fills = vec![SeriesAutoFills::of(
            first.fill_written,
            first.no_fill,
            &self.point_fills,
        )];
        let fills = pie_slice_fills(
            (first.fill, first.gradient, first.pattern),
            self.point_fills,
            (slice_count, slice_style, rules.draws_style_look()),
            warnings,
        )?;
        let outlines = self.outlines.slices(slice_count, |index| {
            pie_style_outline(
                palette,
                style_row,
                uniform_colors,
                series_count,
                slice_count,
                index,
            )
        });
        let labels = first.labels.drawn(
            (&PIE_LABEL_POSITIONS, true, false, true, rules),
            text,
            warnings,
        );
        let series_fill = match fills.first().ok_or(ChartReason::NoSeries)? {
            SliceFill::Color(color) => SeriesFill::Color(color.clone()),
            SliceFill::Gradient(gradient) => SeriesFill::Gradient(gradient.clone()),
            SliceFill::Pattern(pattern) => SeriesFill::Pattern(pattern.clone()),
        };
        let series = vec![Series {
            fill: series_fill,
            values,
            name: first.name,
            labels,
        }];
        Ok(ResolvedPieSeries {
            series,
            categories: first.categories,
            shadows,
            bevels,
            auto_fills,
            fills,
            outlines,
            label_place,
            point_count: slice_count,
            series_count,
            uniform_colors,
            first_angle: self.first_angle,
            view: self.view,
            series_explosion: self.series_explosion,
            point_explosions: self.point_explosions,
            leader_lines: self.leader_lines,
        })
    }
}

/// Style-derived slice outline for a pie or of-pie slice at `index`.
pub(super) fn pie_style_outline(
    palette: Option<StylePalette>,
    style_row: StyleRow,
    uniform_colors: bool,
    series_count: usize,
    point_count: usize,
    index: usize,
) -> Option<SliceOutline> {
    let palette = palette?;
    let (slot, total) = if uniform_colors {
        (0, series_count)
    } else {
        (index, point_count)
    };
    style_outline_color(style_row, palette, slot, total).map(style_slice_outline)
}

/// Resolved first-series data shared by `<c:pieChart>` and `<c:ofPieChart>`.
pub(super) struct ResolvedPieSeries {
    pub(super) series: Vec<Series>,
    pub(super) categories: super::CategoryCache,
    pub(super) shadows: Vec<super::SeriesShadows>,
    pub(super) bevels: Vec<SeriesBevels>,
    pub(super) auto_fills: Vec<SeriesAutoFills>,
    pub(super) fills: Vec<SliceFill>,
    pub(super) outlines: Vec<Option<SliceOutline>>,
    pub(super) label_place: PieLabelPlace,
    pub(super) point_count: usize,
    pub(super) series_count: usize,
    pub(super) uniform_colors: bool,
    first_angle: i64,
    view: Option<PieView>,
    series_explosion: u32,
    point_explosions: Vec<(usize, u32)>,
    leader_lines: Option<Look<LeaderLines>>,
}

/// A doughnut group (`c:doughnutChart`, ECMA-376 Part 1, 21.2.2.50) as the part writes it.
pub(super) struct DoughnutGroup {
    /// Where the first slice starts, in degrees clockwise from the top (`c:firstSliceAng`), 0
    /// when it does not read.
    first_angle: i64,
    /// The inner hole diameter as a percentage of the outer diameter (`c:holeSize`), `0` when the
    /// part omits `c:holeSize` (matching Word, which draws no hole when omitted).
    hole_size: u32,
    /// Whether the group writes that the colors of its points do not vary (`c:varyColors` of
    /// `0` or `false`), so that each ring has its series' color.
    uniform_colors: bool,
    /// The series (`c:ser`), in their order from innermost ring to outermost ring.
    series: Vec<DoughnutSeries>,
}

/// One series (ring) of a [`DoughnutGroup`].
struct DoughnutSeries {
    series: ChartSeries,
    points: PiePoints,
    label_position: DataLabelPosition,
    leader_lines: Option<Look<LeaderLines>>,
}

impl DoughnutGroup {
    /// Reads the doughnut group `node`, whose series are `series` and whose data labels are
    /// `group_labels`.
    pub(super) fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let first_angle = read_value(reader, node, "firstSliceAng", |v| {
            v.parse::<i64>()
                .ok()
                .filter(|a| (0..=LARGEST_ANGLE).contains(a))
        })
        .unwrap_or(0);
        let hole_size = read_value(reader, node, "holeSize", |v| {
            f_office_drawingml::chart_percent(v)
                .filter(|&n| (0..PERCENT).contains(&n))
                .and_then(|n| u32::try_from(n).ok())
        })
        .unwrap_or(0);
        let uniform_colors = Flag::of(reader.doc, node, "varyColors") == Flag::Off;
        let series = series
            .into_iter()
            .map(|ser| {
                let points = points_of(reader, ser);
                let labels_node = reader.doc.child(ser, C, "dLbls").or(group_labels);
                let label_position = labels_node.map_or(DataLabelPosition::Default, |labels| {
                    DataLabelPosition::of(reader.doc, labels)
                });
                let leader_lines = labels_node.and_then(|labels| leader_lines_of(reader, labels));
                let series =
                    ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val");
                DoughnutSeries {
                    series,
                    points,
                    label_position,
                    leader_lines,
                }
            })
            .collect();
        Self {
            first_angle,
            hole_size,
            uniform_colors,
            series,
        }
    }
}

/// The positions at which a pie accepts data labels into layout (`Default` and `BestFit` are
/// placed at the best fit on a flat pie, and when moved by a per-point manual layout on a 3-D pie;
/// unmoved `BestFit` labels of a 3-D pie fail closed in layout).
pub(super) const PIE_LABEL_POSITIONS: [DataLabelPosition; 5] = [
    DataLabelPosition::Default,
    DataLabelPosition::BestFit,
    DataLabelPosition::Center,
    DataLabelPosition::InsideEnd,
    DataLabelPosition::OutsideEnd,
];

/// The positions at which a doughnut draws its data labels: omitted (`Default`) or `Center`,
/// both centered on each ring's midpoint.
const DOUGHNUT_LABEL_POSITIONS: [DataLabelPosition; 2] =
    [DataLabelPosition::Default, DataLabelPosition::Center];

/// Where the data labels `labels` at `position` stand on a pie, or [`ChartReason::PieLabels`]
/// for a position whose room F-Office does not know.
pub(super) fn label_place(
    labels: &LabelMarkup,
    position: DataLabelPosition,
) -> Result<PieLabelPlace, ChartReason> {
    if matches!(labels, LabelMarkup::Hidden) {
        return Ok(PieLabelPlace::Center);
    }
    match position {
        DataLabelPosition::Center => Ok(PieLabelPlace::Center),
        DataLabelPosition::InsideEnd => Ok(PieLabelPlace::InnerEnd),
        DataLabelPosition::OutsideEnd => Ok(PieLabelPlace::OuterEnd),
        DataLabelPosition::Default | DataLabelPosition::BestFit => Ok(PieLabelPlace::BestFit),
        DataLabelPosition::InsideBase
        | DataLabelPosition::Top
        | DataLabelPosition::Bottom
        | DataLabelPosition::Left
        | DataLabelPosition::Right
        | DataLabelPosition::Other => Err(ChartReason::PieLabels),
    }
}

/// The point properties read from the first series of a pie: each point's own fill, the series'
/// pull-out, each point's own pull-out, and the outlines of the series and its points.
#[derive(Default)]
struct PiePoints {
    fills: Vec<PointFill>,
    series_explosion: u32,
    point_explosions: Vec<(usize, u32)>,
    outlines: WrittenOutlines,
}

/// The own fills and pull-outs of the points of the series `ser` by their index, and the series'
/// own pull-out.
fn points_of(reader: &mut PartReader, ser: NodeId) -> PiePoints {
    let doc = reader.doc;
    let series_explosion = explosion_of(reader, ser).unwrap_or(0);
    let mut fills = Vec::new();
    let mut point_explosions = Vec::new();
    let mut outlines = WrittenOutlines {
        series: doc
            .child(ser, C, "spPr")
            .map_or(WrittenSliceLine::Inherit, |props| outline_of(doc, props)),
        points: Vec::new(),
    };
    for point in doc.child_elements(ser).filter(|&n| doc.is(n, C, "dPt")) {
        let Some(index) = read_value(reader, point, "idx", |v| v.parse::<usize>().ok()) else {
            continue;
        };
        if let Some(explosion) = explosion_of(reader, point) {
            point_explosions.push((index, explosion));
        }
        if let Some(props) = doc.child(point, C, "spPr") {
            outlines.points.push((index, outline_of(doc, props)));
        }
        fills.push(point_fill(doc, point, index));
    }
    PiePoints {
        fills,
        series_explosion,
        point_explosions,
        outlines,
    }
}

/// The own fills of the points (`c:dPt`) of `ser`.
pub(super) fn point_fills_of(reader: &mut PartReader, ser: NodeId) -> Vec<PointFill> {
    points_of(reader, ser).fills
}

/// The own solid, linear gradient, or pattern fill of the point `point` at `index` (`c:dPt`).
fn point_fill(doc: &f_office_xml::Document, point: NodeId, index: usize) -> PointFill {
    let mut warnings = Warnings::new();
    let props = doc.child(point, C, "spPr");
    let written =
        props.is_some_and(|props| FILLS.iter().any(|name| doc.child(props, A, name).is_some()));
    let fill = props
        .and_then(|props| doc.child(props, A, "solidFill"))
        .and_then(|solid| DrawColor::read(doc, solid, &mut warnings));
    let gradient = props
        .filter(|_| fill.is_none())
        .and_then(|props| doc.child(props, A, "gradFill"))
        .and_then(|grad| LinearGradient::read(doc, grad, &mut warnings));
    let pattern = props
        .filter(|_| fill.is_none() && gradient.is_none())
        .and_then(|props| doc.child(props, A, "pattFill"))
        .and_then(|patt| PatternFill::read(doc, patt, &mut warnings));
    let no_fill = props.is_some_and(|props| doc.child(props, A, "noFill").is_some());
    let shadow = match props {
        None => PointEffect::Series,
        Some(props) if doc.child(props, A, "effectLst").is_some() => PointEffect::Own(
            f_office_drawingml::effect::effects(doc, props, &mut Warnings::new()),
        ),
        Some(_) => PointEffect::Theme,
    };
    let bevel = match props {
        None => PointEffect::Series,
        Some(props) if doc.child(props, A, "sp3d").is_some() => {
            PointEffect::Own(ShapeBevel::read(doc, props, &mut Warnings::new()))
        }
        Some(_) => PointEffect::Theme,
    };
    PointFill {
        index,
        fill: Warned::new(fill, warnings),
        gradient,
        pattern,
        written,
        no_fill,
        shadow,
        bevel,
    }
}

/// The pull-out (`c:explosion`) set on a series or point, in percent of the radius.
fn explosion_of(reader: &mut PartReader, node: NodeId) -> Option<u32> {
    read_value(reader, node, "explosion", |v| v.parse::<u32>().ok())
}

/// The resolved pull-out of each of `count` slices: the series' `series` pull-out, overridden by
/// each point's own entry in `points`.
fn slice_explosions(count: usize, series: u32, points: &[(usize, u32)]) -> Vec<u32> {
    let mut slices = vec![series; count];
    for &(index, value) in points {
        if let Some(slot) = slices.get_mut(index) {
            *slot = value;
        }
    }
    slices
}

/// The part that F-Office draws of a chart whose plot area holds the one pie group of `chart`,
/// on a target whose plot rules `rules` draw pies: its first series' slices, each in its
/// point's own fill, else the series' fill, else the chart style's color ([`SliceStyle`]), and
/// its data labels where they show the values alone at the center, the inner end or the outer
/// end. Pulled-out slices (`c:explosion`) are drawn where `rules` draw them
/// ([`PlotRules::pie_explosion`]). Its data labels stand at a position whose room F-Office knows
/// ([`label_place`]), its first series has a cached value for each point, not all zero, and a
/// fill for each point; its legend and title are as a column chart's, and its chart area without
/// properties takes the style look as a column chart's does. The size of its text is the
/// legend's, or the chart text's without a legend. Any other chart gives the reason of the first
/// condition that it does not meet.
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
    let Some(Group::Pie(pie)) = groups.into_iter().next() else {
        return Err(ChartReason::OtherGroup);
    };
    if !pie.drawn(rules) {
        return Err(ChartReason::OtherGroup);
    }
    let (_, _, palette, style_row, line_mode) = chart_style_modes(style, rules);
    let style_look = palette.is_some();
    let mut warnings = Warnings::new();
    let resolved =
        pie.resolve_first_series((palette, style_row), (blanks, rules), &text, &mut warnings)?;
    let slices = slice_explosions(
        resolved.point_count,
        resolved.series_explosion,
        &resolved.point_explosions,
    );
    let explosion = rules.pie_explosion(resolved.series_explosion, slices)?;
    let leaders = resolved.leader_lines.map(|lines| {
        warnings.extend(lines.warnings, std::convert::identity);
        Box::new(lines.value)
    });
    let group = ChartGroup::Pie {
        first_angle: resolved.first_angle,
        view: resolved.view,
        fills: resolved.fills,
        outlines: resolved.outlines,
        labels: resolved.label_place,
        explosion,
        leaders,
    };
    radial_part(
        doc,
        RadialFrame {
            legend,
            title,
            plot_layout,
            data_table: data_table.is_some(),
            area,
            text,
        },
        (
            resolved.series,
            Vec::new(),
            resolved.shadows,
            resolved.bevels,
            resolved.auto_fills,
            Some(resolved.categories),
            group,
        ),
        (style_look, style_row, line_mode, rules),
        warnings,
    )
}

/// The part that F-Office draws of a chart whose plot area holds one doughnut group
/// (`c:doughnutChart`), on a target whose plot rules `rules` draw doughnuts
/// ([`PlotRules::doughnut_group`]). Each series draws one concentric ring from inside out, with
/// its slice fills in [`SeriesFill::Points`], and default or centered data labels on each ring's
/// midpoint. Non-zero slice explosions and non-center data label positions are left out.
pub(super) fn doughnut_part(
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
    let Some(Group::Doughnut(doughnut)) = groups.into_iter().next() else {
        return Err(ChartReason::OtherGroup);
    };
    let (first_angle, hole_size) = (doughnut.first_angle, doughnut.hole_size);
    let _ = rules.doughnut_group(first_angle, hole_size, Vec::new())?;
    if doughnut.series.is_empty() {
        return Err(ChartReason::NoSeries);
    }
    let (_, _, palette, style_row, line_mode) = chart_style_modes(style, rules);
    let style_look = palette.is_some();
    let mut warnings = Warnings::new();
    let rings = doughnut_series(
        doughnut,
        (blanks, palette, style_row, rules),
        &text,
        &mut warnings,
    )?;
    let group = rules.doughnut_group(first_angle, hole_size, rings.ring_outlines)?;
    radial_part(
        doc,
        RadialFrame {
            legend,
            title,
            plot_layout,
            data_table: data_table.is_some(),
            area,
            text,
        },
        (
            rings.series,
            rings.outlines,
            rings.shadows,
            rings.bevels,
            rings.auto_fills,
            rings.first_categories,
            group,
        ),
        (style_look, style_row, line_mode, rules),
        warnings,
    )
}

/// Cached categories of a series, as [`category_names`] accepts them.
type CategoryTexts = Option<super::CategoryCache>;

/// Resolved concentric rings of a doughnut chart.
struct DoughnutRings {
    series: Vec<Series>,
    outlines: Vec<Option<ShapeLook>>,
    ring_outlines: Vec<Vec<Option<ShapeLook>>>,
    shadows: Vec<super::SeriesShadows>,
    bevels: Vec<SeriesBevels>,
    auto_fills: Vec<SeriesAutoFills>,
    first_categories: CategoryTexts,
}

/// Validated doughnut ring with drawn values before fills, outlines, and labels are resolved.
struct PreparedDoughnutRing {
    ring: DoughnutSeries,
    values: Vec<Option<super::Decimal>>,
}

/// Validates every ring of `doughnut` and draws its cached values, returning the prepared rings
/// and the widest ring's point count (`max_categories`).
fn prepare_doughnut_rings(
    series: Vec<DoughnutSeries>,
    blanks: super::BlankPoints,
    rules: PlotRules,
) -> Result<(Vec<PreparedDoughnutRing>, usize), ChartReason> {
    let mut prepared = Vec::with_capacity(series.len());
    let mut max_categories = 0_usize;
    for mut ring in series {
        if ring.points.series_explosion > 0
            || ring.points.point_explosions.iter().any(|&(_, e)| e > 0)
        {
            return Err(ChartReason::PieExplosion);
        }
        if !matches!(ring.series.labels, LabelMarkup::Hidden)
            && !DOUGHNUT_LABEL_POSITIONS.contains(&ring.label_position)
        {
            return Err(ChartReason::PieLabels);
        }
        let values = std::mem::replace(&mut ring.series.values, super::CachedValues::Unread)
            .drawn((true, false, blanks), rules)?;
        max_categories = max_categories.max(values.len());
        prepared.push(PreparedDoughnutRing { ring, values });
    }
    Ok((prepared, max_categories))
}

/// Resolves every ring series of `doughnut` into drawn [`Series`] with per-point fills, returning
/// the legend swatch outlines (from ring 0 across all `categories` entries), per-ring slice
/// outlines, ring shadows and bevels, auto-fill flags, and ring 0's category names.
fn doughnut_series(
    doughnut: DoughnutGroup,
    (blanks, palette, style_row, rules): (
        super::BlankPoints,
        Option<StylePalette>,
        StyleRow,
        PlotRules,
    ),
    text: &super::ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DoughnutRings, ChartReason> {
    let count = doughnut.series.len();
    let uniform = doughnut.uniform_colors;
    let (prepared, max_categories) = prepare_doughnut_rings(doughnut.series, blanks, rules)?;
    let mut first_categories = None;
    let mut first_outlines = Vec::new();
    let mut ring_outlines = Vec::with_capacity(count);
    let mut drawn = Vec::with_capacity(count);
    let mut shadows = Vec::with_capacity(count);
    let mut bevels = Vec::with_capacity(count);
    let mut auto_fills = Vec::with_capacity(count);
    for (index, PreparedDoughnutRing { mut ring, values }) in prepared.into_iter().enumerate() {
        let slice_count = values.len();
        let resolved_count = if index == 0 {
            max_categories
        } else {
            slice_count
        };
        let style = doughnut_slice_style(palette, ring.series.fill_written, uniform, index, count);
        shadows.push(SeriesEffects::from_points(
            ring.series.shadow,
            &ring.points.fills,
            |p| p.index,
            |p| &p.shadow,
        ));
        bevels.push(SeriesEffects::from_points(
            ring.series.bevel,
            &ring.points.fills,
            |p| p.index,
            |p| &p.bevel,
        ));
        auto_fills.push(SeriesAutoFills::of(
            ring.series.fill_written,
            ring.series.no_fill,
            &ring.points.fills,
        ));
        let fills = slice_fills(
            ring.series.fill,
            ring.points.fills,
            (resolved_count, style),
            warnings,
        )?;
        if let LabelMarkup::Values {
            leader_lines: ref mut markup_leaders,
            ..
        } = ring.series.labels
            && markup_leaders.is_none()
        {
            *markup_leaders = ring.leader_lines.map(Box::new);
        }
        let labels = ring.series.labels.drawn(
            (&DOUGHNUT_LABEL_POSITIONS, true, false, true, rules),
            text,
            warnings,
        );
        let outlines: Vec<Option<ShapeLook>> = ring
            .points
            .outlines
            .slices(resolved_count, |slice_idx| {
                let palette = palette?;
                let (slot, total) = if uniform {
                    (index, count)
                } else {
                    (slice_idx, resolved_count)
                };
                style_outline_color(style_row, palette, slot, total).map(style_slice_outline)
            })
            .into_iter()
            .map(|o| o.map(|slice| slice.look))
            .collect();
        if index == 0 {
            first_categories = Some(ring.series.categories);
            ring_outlines.push(outlines.iter().take(slice_count).cloned().collect());
            first_outlines = outlines;
        } else {
            ring_outlines.push(outlines);
        }
        drawn.push(Series {
            fill: SeriesFill::Points(fills),
            values,
            name: ring.series.name,
            labels,
        });
    }
    Ok(DoughnutRings {
        series: drawn,
        outlines: first_outlines,
        ring_outlines,
        shadows: super::series_effects(shadows),
        bevels: super::series_effects(bevels),
        auto_fills,
        first_categories,
    })
}

/// Style-color assignment for one ring of a doughnut group.
const fn doughnut_slice_style(
    palette: Option<StylePalette>,
    fill_written: bool,
    uniform: bool,
    index: usize,
    count: usize,
) -> SliceStyle {
    match palette {
        None => SliceStyle::Unstyled,
        Some(_) if fill_written => SliceStyle::Unstyled,
        Some(palette) if uniform => SliceStyle::BySeries {
            palette,
            index,
            count,
        },
        Some(palette) => SliceStyle::ByPoint(palette),
    }
}

/// Frame fields shared when building a drawn [`Part`] for a pie or doughnut chart.
pub(super) struct RadialFrame {
    pub(super) legend: Option<super::Legend>,
    pub(super) title: super::TitleState,
    pub(super) plot_layout: Option<super::ManualLayout>,
    pub(super) data_table: bool,
    pub(super) area: ElementLook,
    pub(super) text: super::ChartText,
}

/// Builds the drawn [`Part`] for a radial chart (pie or doughnut) once its `series` and `group`
/// have been resolved.
#[expect(
    clippy::type_complexity,
    reason = "internal radial part assembler shared by pie, doughnut, and of-pie"
)]
pub(super) fn radial_part(
    doc: &Document,
    frame: RadialFrame,
    (
        series,
        series_outlines,
        series_shadows,
        series_bevels,
        series_auto_fills,
        first_categories,
        group,
    ): (
        Vec<Series>,
        Vec<Option<ShapeLook>>,
        Vec<super::SeriesShadows>,
        Vec<SeriesBevels>,
        Vec<SeriesAutoFills>,
        CategoryTexts,
        ChartGroup,
    ),
    (style_look, style_row, line_mode, rules): (bool, StyleRow, StyleLineMode, PlotRules),
    mut warnings: Warnings<DrawingMlWarning>,
) -> Result<Look<Part>, ChartReason> {
    let allow_unequal = matches!(group, ChartGroup::Doughnut { .. });
    let categories = categories_of(&series, allow_unequal, frame.data_table)?;
    let legend = drawn_legend(frame.legend, &frame.text);
    let label_size = legend.size;
    let title = drawn_title(frame.title, rules, &frame.text, &mut warnings)?;
    let plot_place = plot_place(frame.plot_layout.as_ref());
    let lines = DrawnLines::of(
        doc,
        frame.area,
        (None, None, ElementLook::none(), super::AxisTicks::NONE),
        (None, None, ElementLook::none(), super::AxisTicks::NONE),
        (false, line_mode),
        &mut warnings,
    );
    warnings.extend(legend.fill.warnings, std::convert::identity);
    let none = || ShapeLook::plain(Geometry::Line, None, None);
    let mut part = Part {
        area: lines.area,
        corners: super::Corners::Square,
        columns: Columns {
            series,
            categories,
            group,
            title,
            legend: legend.place,
            legend_box: legend.layout,
            legend_overlay: legend.overlay,
            label_size,
            legend_size: label_size,
            value_label_size: label_size,
            text_size: frame.text.size(None),
            text_font: frame.text.font(None),
            font: legend.font.clone(),
            category_font: None,
            category_complex_font: None,
            axis_styles: super::AxisStyles::default(),
            gridlines: None,
            minor_gridlines: None,
            x_gridlines: None,
            x_minor_gridlines: None,
            axis: none(),
            value_axis: none(),
            ticks: lines.ticks,
            plot_place,
            scale: SetScale::default(),
            category_crossing: Some(super::CategoryCrossing::AutoZero),
            value_crossing: super::ValueCrossing::Start,
            axis_titles: AxisTitles::NONE,
            value_format: None,
            x_format: None,
            category_names: category_names(first_categories, None, categories, rules),
            category_levels: None,
            value_label_fill: None,
            category_label_fill: None,
            legend_font: legend.font,
            legend_complex_font: legend.complex_font,
            legend_fill: legend.fill.value,
            legend_text: legend.text,
            other_labels: false,
            axis_forms: super::AxisForms::default(),
            secondary_axis: None,
            data_table: None,
            display_units: None,
            unit_label: None,
            draw_unit_labels: false,
            plot_area_look: None,
            plot_area_picture: None,
            area_picture: None,
            legend_box_look: style_look
                .then_some(legend.box_look)
                .flatten()
                .map(Box::new),
            series_outlines,
            series_inversions: Vec::new(),
            series_shadows,
            series_bevels,
            series_auto_fills,
            style_fill_index: style_row.fill_style_index(),
            style_effect_index: style_row.effect_style_index(),
            series_error_bars: Vec::new(),
            series_trendlines: Vec::new(),
            backward_categories: 0,
            empty_date_slots: Vec::new(),
            date_major_ticks: Vec::new(),
            vary_points: None,
            span_blanks: super::BlankSpan::Gap,
            scatter_cross_between: super::ScatterCrossBetween::default(),
            series_axis: None,
        },
    };
    if line_mode.is_dark() {
        apply_dark_text_defaults(&mut part.columns);
    }
    Ok(Warned::new(part, warnings))
}

/// Which color of the chart's style a slice takes when neither its point nor its series names a
/// fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SliceStyle {
    /// None: the target does not draw the style look, the chart names an unsupported chart style,
    /// or the series names a fill.
    Unstyled,
    /// The style's color of the slice's place among the points, as the style colors the series
    /// of a column group: the colors of the points vary (`c:varyColors` on or not written).
    ByPoint(StylePalette),
    /// The style's color of the series' place `index` in a group of `count` series: the colors of
    /// the points do not vary.
    BySeries {
        palette: StylePalette,
        index: usize,
        count: usize,
    },
}

impl SliceStyle {
    /// The color of slice `index` of `count` slices, [`ChartReason::SeriesFill`] when the slice
    /// takes no style color, or [`ChartReason::StyleColors`] when the style's color of its place
    /// is not known.
    fn color(self, index: usize, count: usize) -> Result<DrawColor, ChartReason> {
        let color = match self {
            Self::Unstyled => return Err(ChartReason::SeriesFill),
            Self::ByPoint(palette) => style_color_for(palette, index, count),
            Self::BySeries {
                palette,
                index: series,
                count: total,
            } => style_color_for(palette, series, total),
        };
        color.ok_or(ChartReason::StyleColors)
    }
}

/// What a pie's series fills its slices with: a solid color, a linear gradient or a pattern.
type SliceSeriesFill = (
    Look<Option<DrawColor>>,
    Option<LinearGradient>,
    Option<PatternFill>,
);

/// The slice fill of a point or a series without a solid fill: its gradient, else its pattern.
fn other_slice_fill(
    gradient: Option<LinearGradient>,
    pattern: Option<PatternFill>,
) -> Option<SliceFill> {
    gradient
        .map(SliceFill::Gradient)
        .or_else(|| pattern.map(SliceFill::Pattern))
}

/// Resolves the [`SliceFill`] of each of `count` pie slices: its point's own solid or (when
/// `all_fills` holds) linear gradient or pattern fill, else the series' fill of these kinds, else, when the point names no fill, the color that `style` gives it.
pub(super) fn pie_slice_fills(
    (own, own_gradient, own_pattern): SliceSeriesFill,
    mut point_fills: Vec<PointFill>,
    (count, style, all_fills): (usize, SliceStyle, bool),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Vec<SliceFill>, ChartReason> {
    let own_other = other_slice_fill(own_gradient, own_pattern);
    let mut series_warnings = Some(own.warnings);
    (0..count)
        .map(|index| {
            let point = point_fills
                .iter()
                .position(|p| p.index == index)
                .map(|at| point_fills.swap_remove(at));
            let written = point.as_ref().is_some_and(|p| p.written);
            if let Some(p) = point {
                warnings.extend(p.fill.warnings, std::convert::identity);
                if let Some(color) = p.fill.value {
                    return Ok(SliceFill::Color(color));
                }
                let other = other_slice_fill(p.gradient, p.pattern);
                if let Some(fill) = other.filter(|_| all_fills) {
                    return Ok(fill);
                }
                if written {
                    return Err(ChartReason::SeriesFill);
                }
            }
            if let Some(w) = series_warnings.take() {
                warnings.extend(w, std::convert::identity);
            }
            if let Some(color) = &own.value {
                Ok(SliceFill::Color(color.clone()))
            } else if let Some(fill) = own_other.as_ref().filter(|_| all_fills) {
                Ok(fill.clone())
            } else {
                style.color(index, count).map(SliceFill::Color)
            }
        })
        .collect()
}

/// The fill of each of `count` slices: its point's own solid fill, else the series' fill `own`,
/// else, when the point names no fill, the color that `style` gives it. The fills that F-Office
/// draws add their warnings to `warnings`; a slice without a fill gives the reason of
/// [`SliceStyle::color`], or [`ChartReason::SeriesFill`] when its point names another fill.
pub(super) fn slice_fills(
    own: Look<Option<DrawColor>>,
    mut point_fills: Vec<PointFill>,
    (count, style): (usize, SliceStyle),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Vec<DrawColor>, ChartReason> {
    let mut series_warnings = Some(own.warnings);
    (0..count)
        .map(|index| {
            let written = point_fills.iter().any(|p| p.index == index && p.written);
            let point = point_fills
                .iter()
                .position(|p| p.index == index && p.fill.value.is_some())
                .map(|at| point_fills.swap_remove(at).fill);
            let look = point.unwrap_or_else(|| {
                Warned::new(
                    own.value.clone(),
                    series_warnings.take().unwrap_or_default(),
                )
            });
            warnings.extend(look.warnings, std::convert::identity);
            match look.value {
                Some(fill) => Ok(fill),
                None if written => Err(ChartReason::SeriesFill),
                None => style.color(index, count),
            }
        })
        .collect()
}

/// Whether `point_fills` carries at least one drawn solid/pattern/`noFill` override within
/// `0..count` (or covers every point in `0..count` when `require_all` is true).
pub(super) fn has_bar_point_override(
    point_fills: &[PointFill],
    count: usize,
    require_all: bool,
    allow_patterns: bool,
) -> bool {
    let drawn = |p: &PointFill| {
        p.fill.value.is_some() || p.no_fill || (allow_patterns && p.pattern.is_some())
    };
    if require_all {
        count > 0 && (0..count).all(|i| point_fills.iter().any(|p| p.index == i && drawn(p)))
    } else {
        point_fills.iter().any(|p| p.index < count && drawn(p))
    }
}

/// Resolves per-point `c:dPt` fills for a bar/column series of `count` points with base solid or
/// pattern fill (`own`, `base_pattern`, `base_no_fill`), returning `SeriesFill::Points` for a
/// single-series bar chart when every point has a solid color (so its legend lists categories), or
/// `SeriesFill::BarPoints` otherwise.
pub(super) fn resolve_bar_point_fills(
    own: Look<Option<DrawColor>>,
    base_pattern: Option<PatternFill>,
    base_no_fill: bool,
    mut point_fills: Vec<PointFill>,
    (count, single_series, allow_patterns): (usize, bool, bool),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<SeriesFill, ChartReason> {
    warnings.extend(own.warnings, std::convert::identity);
    let base = match (own.value, base_pattern, base_no_fill) {
        (Some(c), _, _) => Some(BarPointFill::Color(c)),
        (None, Some(p), _) => Some(BarPointFill::Pattern(p)),
        (None, None, true) => Some(BarPointFill::None),
        (None, None, false) => None,
    };
    let mut resolved = Vec::with_capacity(count);
    for index in 0..count {
        let point = point_fills
            .iter()
            .position(|p| p.index == index)
            .map(|at| point_fills.swap_remove(at));
        let item = resolve_one_bar_point(point, base.as_ref(), allow_patterns, warnings)?;
        resolved.push(item);
    }
    if single_series
        && resolved
            .iter()
            .all(|fill| matches!(fill, BarPointFill::Color(_)))
    {
        let colors = resolved
            .into_iter()
            .filter_map(|fill| match fill {
                BarPointFill::Color(c) => Some(c),
                BarPointFill::Pattern(_) | BarPointFill::None => None,
            })
            .collect();
        return Ok(SeriesFill::Points(colors));
    }
    let vary_legend = single_series
        && resolved
            .iter()
            .all(|fill| !matches!(fill, BarPointFill::None));
    Ok(SeriesFill::BarPoints {
        base: Box::new(base.unwrap_or(BarPointFill::None)),
        points: resolved,
        vary_legend,
    })
}

/// Resolves a single `c:dPt` entry against the series `base` fill.
fn resolve_one_bar_point(
    point: Option<PointFill>,
    base: Option<&BarPointFill>,
    allow_patterns: bool,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<BarPointFill, ChartReason> {
    let fallback = || base.cloned().ok_or(ChartReason::SeriesFill);
    match point {
        Some(p) => {
            warnings.extend(p.fill.warnings, std::convert::identity);
            match (p.fill.value, p.pattern) {
                (Some(c), _) => Ok(BarPointFill::Color(c)),
                (None, Some(patt)) if allow_patterns => Ok(BarPointFill::Pattern(patt)),
                (None, _) if p.no_fill => Ok(BarPointFill::None),
                (None, _) => fallback(),
            }
        }
        None => fallback(),
    }
}

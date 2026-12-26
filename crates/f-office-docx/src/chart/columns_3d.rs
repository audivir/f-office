//! The 3-D bar groups of a chart part (`c:bar3DChart`, ECMA-376 Part 1, 21.2.2.15): what a 3-D
//! group adds to a bar group as the part writes it, and the drawn cases of clustered, stacked, and
//! 100%-stacked columns of box shape and clustered columns of the other shapes, seen with
//! right-angle axes, that a target whose plot rules draw them ([`PlotRules::draws_columns_3d`])
//! draws.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::ShapeLook;
use f_office_units::Length;
use f_office_units::scale::{DEGREE, FULL_TURN, PERCENT, QUARTER_TURN};
use f_office_warnings::Warnings;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use super::{
    AxisTextStyle, AxisTicks, BarDirection, BarGrouping, BarStacking, ChartGroup, ChartReason,
    ChartSeries, DrawnGroup, Flag, PlotRules, StylePalette, line_or_area_grouping, read_value,
    style_color_for, style_slot_count, val_case,
};
use crate::ns::{A, C};
use crate::params::{
    CHART_DEPTH_PERCENT, CHART_DEPTH_PERCENTS, CHART_GAP_DEPTH, CHART_HEIGHT_PERCENTS,
    CHART_LARGEST_GAP, CHART_VIEW_DEFAULT_PERSPECTIVE, CHART_VIEW_LARGEST_PERSPECTIVE,
};
use crate::props::FontRef;
use crate::reader::PartReader;
use f_office_warnings::Warned;

/// The largest tilt and turn of a drawn right-angle 3-D column chart's view, in degrees: a
/// quarter turn.
const LARGEST_ANGLE: i64 = QUARTER_TURN / DEGREE;

/// A full turn in degrees (360), used for the front-hemisphere wrap of perspective `c:rotY`.
const FULL_TURN_DEGREES: i64 = FULL_TURN / DEGREE;

/// A half turn in degrees (180), the boundary where perspective `c:rotY` flips to the right side wall.
const HALF_TURN_DEGREES: i64 = FULL_TURN_DEGREES / 2;

/// Three quarters of a full turn in degrees (270), the lower bound of the left-side front
/// hemisphere (`270..=360`) for perspective `c:rotY`.
const THREE_QUARTER_TURN_DEGREES: i64 = FULL_TURN_DEGREES - LARGEST_ANGLE;

/// The shape of a 3-D bar series' columns (`ST_Shape`, ECMA-376 Part 1, 21.2.3.40).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BarShape {
    /// A box (`box`), the default.
    #[default]
    Box,
    /// An elliptic cylinder in the box's footprint (`cylinder`).
    Cylinder,
    /// A cone in the box's footprint with its apex at the column's value (`cone`).
    Cone,
    /// A cone in the box's footprint with its apex at the chart's largest value, cut flat at the
    /// column's value (`coneToMax`).
    ConeToMax,
    /// A pyramid on the box's footprint with its apex at the column's value (`pyramid`).
    Pyramid,
    /// A pyramid on the box's footprint with its apex at the chart's largest value, cut flat at
    /// the column's value (`pyramidToMax`).
    PyramidToMax,
}

/// `ST_Shape`, the shape of a 3-D bar series' columns.
const BAR_SHAPE: &Values<BarShape> = &Values::new(&[
    own("box", BarShape::Box),
    own("cylinder", BarShape::Cylinder),
    own("cone", BarShape::Cone),
    own("coneToMax", BarShape::ConeToMax),
    own("pyramid", BarShape::Pyramid),
    own("pyramidToMax", BarShape::PyramidToMax),
]);

/// The fill and solid outline of one 3-D chart wall (`c:floor`, `c:sideWall`, or `c:backWall`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WallLook {
    /// Solid fill color of the wall, or `None` when unfilled or `a:noFill`.
    pub(crate) fill: Option<DrawColor>,
    /// Solid outline of the wall, read as a line shape (`a:ln`), or `None` when omitted or
    /// `a:noFill`.
    pub(crate) line: Option<ShapeLook>,
    /// Whether an omitted `<c:spPr>` or `<a:ln>` on `<c:floor>` should adopt the chart style's
    /// default line look when resolved against the chart style.
    pub(crate) default_line: bool,
}

/// The kind of a non-bar 3-D (or top-down 2-D surface) chart group (`c:line3DChart`,
/// `c:area3DChart`, `c:surface3DChart`, or `c:surfaceChart`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scene3DKind {
    /// `<c:line3DChart>`: one 3-D ribbon strip per series depth row (`grouping="standard"`).
    Lines,
    /// `<c:area3DChart>`: `Clustered` (`standard`, one prism per series depth row), `Stacked`, or
    /// `PercentStacked` (single depth slice).
    Areas {
        /// Stacking mode of the 3-D area series.
        stacking: BarStacking,
    },
    /// `<c:surface3DChart>` or top-down 2-D `<c:surfaceChart>`.
    Surface {
        /// Whether `<c:wireframe val="1"/>` draws contour-colored wireframe strokes instead of
        /// filled shaded elevation bands.
        wireframe: bool,
        /// Whether the chart is a top-down 2-D `<c:surfaceChart>` (`rotX = 90°`, `rotY = 0°`).
        top_down: bool,
        /// Style palette used to color elevation bands when series omit explicit `<c:spPr>`.
        palette: Option<StylePalette>,
    },
}

/// A resolved `<c:line3DChart>`, `<c:area3DChart>`, `<c:surface3DChart>`, or `<c:surfaceChart>`
/// group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scene3DGroup {
    /// Which 3-D chart kind this group draws.
    pub(crate) kind: Scene3DKind,
    /// Gap in depth between/around depth rows, as a percentage of one series depth (`c:gapDepth`).
    pub(crate) gap_depth: i64,
    /// The 3-D view (`c:view3D`, or top-down `rotX = 90°, rotY = 0°` for `<c:surfaceChart>`).
    pub(crate) view: ColumnView,
    /// The floor, side wall, and back wall looks (`[floor, sideWall, backWall]`).
    pub(crate) walls: Box<[WallLook; 3]>,
}

/// Resolved depth-axis (`<c:serAx>`) label, line, and tick settings for a 3-D chart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SeriesAxis {
    /// Whether `<c:serAx>` is deleted or sets `<c:tickLblPos val="none"/>`.
    pub(crate) hidden: bool,
    /// Font size of depth-axis labels.
    pub(crate) label_size: Length,
    /// Font of depth-axis labels.
    pub(crate) font: FontRef,
    /// Bold, italic, and capitalization of depth-axis labels.
    pub(crate) style: AxisTextStyle,
    /// Explicit fill color of depth-axis labels, if any.
    pub(crate) label_fill: Option<DrawColor>,
    /// Depth-axis line look (`c:spPr` or chart style default when drawn).
    pub(crate) line: ShapeLook,
    /// Major and minor tick marks drawn along the depth axis.
    pub(crate) ticks: AxisTicks,
}

/// Parsed markup of a `<c:line3DChart>`, `<c:area3DChart>`, `<c:surface3DChart>`, or
/// `<c:surfaceChart>` group before target-rule resolution.
pub(super) struct Scene3DMarkup {
    kind: Scene3DMarkupKind,
    gap_depth: i64,
    view: Option<WrittenView>,
    walls: Option<Box<[WallLook; 3]>>,
    series: Vec<ChartSeries>,
}

enum Scene3DMarkupKind {
    Lines { supported_grouping: bool },
    Areas { grouping: Option<BarStacking> },
    Surface { wireframe: bool, top_down: bool },
}

impl Scene3DMarkup {
    /// Reads `<c:line3DChart>` from `node`.
    pub(super) fn read_line_3d(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
        (view, walls): (Option<NodeId>, Option<[WallLook; 3]>),
    ) -> Self {
        let doc = reader.doc;
        let supported_grouping = matches!(
            doc.child(node, C, "grouping")
                .and_then(|g| doc.attribute(g, None, "val")),
            None | Some("standard")
        );
        let gap_depth = read_gap_depth(reader, node);
        let parsed = series
            .into_iter()
            .map(|ser| ChartSeries::read(reader, (ser, group_labels), ribbon_fill_node, "val"))
            .collect();
        Self {
            kind: Scene3DMarkupKind::Lines { supported_grouping },
            gap_depth,
            view: read_view_or_default(reader, view, false),
            walls: walls.map(Box::new),
            series: parsed,
        }
    }

    /// Reads `<c:area3DChart>` from `node`.
    pub(super) fn read_area_3d(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
        (view, walls): (Option<NodeId>, Option<[WallLook; 3]>),
    ) -> Self {
        let doc = reader.doc;
        let grouping = line_or_area_grouping(doc, node);
        let gap_depth = read_gap_depth(reader, node);
        let parsed = series
            .into_iter()
            .map(|ser| {
                ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val")
            })
            .collect();
        Self {
            kind: Scene3DMarkupKind::Areas { grouping },
            gap_depth,
            view: read_view_or_default(reader, view, false),
            walls: walls.map(Box::new),
            series: parsed,
        }
    }

    /// Reads `<c:surface3DChart>` or `<c:surfaceChart>` from `node`.
    pub(super) fn read_surface(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
        (view, walls): (Option<NodeId>, Option<[WallLook; 3]>),
    ) -> Self {
        let doc = reader.doc;
        let top_down = doc.is(node, C, "surfaceChart");
        let wireframe =
            Flag::of(doc, node, "wireframe").reads_on(reader.missing_chart_flags(), false);
        let parsed = series
            .into_iter()
            .map(|ser| {
                ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val")
            })
            .collect();
        Self {
            kind: Scene3DMarkupKind::Surface {
                wireframe,
                top_down,
            },
            gap_depth: CHART_GAP_DEPTH,
            view: read_view_or_default(reader, view, top_down),
            walls: walls.map(Box::new),
            series: parsed,
        }
    }

    /// Resolves this 3-D chart group under `style_palette` and `rules`.
    pub(super) fn drawn(
        mut self,
        style_palette: Option<StylePalette>,
        rules: PlotRules,
    ) -> Result<DrawnGroup, ChartReason> {
        if !rules.draws_columns_3d() || !rules.draws_style_look() {
            return Err(ChartReason::OtherGroup);
        }
        let view = self
            .view
            .and_then(|v| v.seen(rules.missing_view_degrees()))
            .ok_or(ChartReason::OtherGroup)?;
        let walls = self.walls.ok_or(ChartReason::OtherGroup)?;
        let kind = match self.kind {
            Scene3DMarkupKind::Lines { supported_grouping } => {
                if !supported_grouping {
                    return Err(ChartReason::OtherGroup);
                }
                assign_style_colors(&mut self.series, style_palette)?;
                Scene3DKind::Lines
            }
            Scene3DMarkupKind::Areas { grouping } => {
                let stacking = rules.bar_stacking(grouping)?;
                assign_style_colors(&mut self.series, style_palette)?;
                Scene3DKind::Areas { stacking }
            }
            Scene3DMarkupKind::Surface {
                wireframe,
                top_down,
            } => {
                if self.series.len() < 2 {
                    return Err(ChartReason::OtherGroup);
                }
                for one in &mut self.series {
                    if !one.fill_written {
                        one.no_fill = true;
                    }
                }
                Scene3DKind::Surface {
                    wireframe,
                    top_down,
                    palette: style_palette,
                }
            }
        };
        Ok(DrawnGroup {
            group: ChartGroup::Scene3D(Box::new(Scene3DGroup {
                kind,
                gap_depth: self.gap_depth,
                view,
                walls,
            })),
            series: self.series,
            vary_by_category: false,
            vary_line: false,
            x_format: None,
            line_ax_ids: Vec::new(),
        })
    }
}

/// Assigns style-palette fills to any series without an explicit `<c:spPr>` fill.
fn assign_style_colors(
    series: &mut [ChartSeries],
    style_palette: Option<StylePalette>,
) -> Result<(), ChartReason> {
    let Some(palette) = style_palette else {
        return Ok(());
    };
    let total = style_slot_count(series, 0);
    for (index, one) in series.iter_mut().enumerate() {
        if !one.fill_written {
            let slot = one.index.unwrap_or(index);
            let color = style_color_for(palette, slot, total).ok_or(ChartReason::StyleColors)?;
            one.fill = Warned::new(Some(color), Warnings::new());
        }
    }
    Ok(())
}

/// Selects `<c:spPr>` when it has a direct `<a:solidFill>`, otherwise `<c:spPr><a:ln>` for
/// `<c:line3DChart>` ribbons that specify color on the line element.
fn ribbon_fill_node(doc: &Document, props: NodeId) -> Option<NodeId> {
    if doc.child(props, A, "solidFill").is_some() {
        Some(props)
    } else {
        doc.child(props, A, "ln").or(Some(props))
    }
}

/// Reads `<c:gapDepth>`, falling back to [`CHART_GAP_DEPTH`] when omitted or out of range.
fn read_gap_depth(reader: &mut PartReader, node: NodeId) -> i64 {
    read_value(reader, node, "gapDepth", f_office_drawingml::chart_percent)
        .filter(|gap| (0..=CHART_LARGEST_GAP).contains(gap))
        .unwrap_or(CHART_GAP_DEPTH)
}

/// Reads `<c:view3D>` or constructs a default right-angle (or top-down 2-D surface) view.
fn read_view_or_default(
    reader: &mut PartReader,
    view: Option<NodeId>,
    top_down: bool,
) -> Option<WrittenView> {
    if top_down {
        let depth = view
            .and_then(|v| read_value(reader, v, "depthPercent", f_office_drawingml::chart_percent))
            .unwrap_or(CHART_DEPTH_PERCENT);
        return Some(WrittenView {
            tilt: Some(LARGEST_ANGLE),
            turn: Some(0),
            depth,
            height_percent: None,
            perspective: Some(0),
        });
    }
    match view {
        Some(v) => WrittenView::read(reader, v),
        None => Some(WrittenView {
            tilt: None,
            turn: None,
            depth: CHART_DEPTH_PERCENT,
            height_percent: None,
            perspective: None,
        }),
    }
}

/// What a 3-D bar group adds to a bar group, with the chart's view and walls.
pub(super) struct Solid {
    /// The gap in depth in front of and behind the columns, as a percentage of a column's
    /// depth (`c:gapDepth`), [`CHART_GAP_DEPTH`] when it does not read.
    gap_depth: i64,
    /// The shape of each series' columns, in the order of the series: the series' own
    /// `c:shape`, else the group's, else a box.
    shapes: Vec<BarShape>,
    /// The chart's view as it writes it, `None` when unsupported or out of range.
    view: Option<WrittenView>,
    /// The floor, side wall, and back wall looks (`[floor, sideWall, backWall]`), or `None` when
    /// any wall writes an unsupported fill or line kind (gradient, pattern, picture, dashed, or
    /// compound stroke).
    walls: Option<Box<[WallLook; 3]>>,
}

/// The view of a 3-D column or horizontal bar chart (`c:view3D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColumnView {
    /// How far the view looks down onto the floor, in degrees (`c:rotX`).
    pub(crate) tilt: i64,
    /// How far the view looks from the right onto the columns' sides, in degrees (`c:rotY`), or
    /// `270..=360` when looking from the left in perspective mode.
    pub(crate) turn: i64,
    /// The depth of a column as a percentage of its width (`c:depthPercent`),
    /// [`CHART_DEPTH_PERCENT`] when it does not read.
    pub(crate) depth: i64,
    /// The front height of the 3-D walls as a percentage of the front width (`c:hPercent`), or
    /// `None` when `c:hPercent` is omitted (auto-sized to the plot box height).
    pub(crate) height_percent: Option<i64>,
    /// Perspective field-of-view parameter (`c:perspective`, `0..=240`) when right-angle axes are
    /// off (`c:rAngAx` off), or `None` for the right-angle oblique projection (`c:rAngAx` on).
    pub(crate) perspective: Option<i64>,
}

impl ColumnView {
    /// Whether this perspective view looks from the left (`180° < rotY < 360°`), placing the
    /// vertical side wall on the right and moving the left axis edge to `z = floor_depth`.
    pub(crate) const fn looks_from_left(self) -> bool {
        self.perspective.is_some() && self.turn > HALF_TURN_DEGREES && self.turn < FULL_TURN_DEGREES
    }
}

/// The view of a 3-D column chart as its `c:view3D` writes it, before the target fills in omitted
/// tilt or turn defaults.
#[derive(Clone, Copy, Debug)]
struct WrittenView {
    /// The tilt (`c:rotX`) in degrees, `None` when the view does not write it or writes it
    /// without a value.
    tilt: Option<i64>,
    /// The turn (`c:rotY`) in degrees, `None` when the view does not write it or writes it
    /// without a value.
    turn: Option<i64>,
    /// The depth of a column as a percentage of its width (`c:depthPercent`).
    depth: i64,
    /// The front height of the 3-D walls as a percentage of the front width (`c:hPercent`).
    height_percent: Option<i64>,
    /// Perspective angle parameter (`0..=240`) when `c:rAngAx` is off, or `None` when right-angle
    /// axes are on.
    perspective: Option<i64>,
}

impl Solid {
    /// Reads what the 3-D bar group `node` adds, with the chart's view `view` (`c:view3D`) and
    /// walls `walls` (`read_walls`).
    pub(super) fn read(
        reader: &mut PartReader,
        node: NodeId,
        (view, walls): (Option<NodeId>, Option<[WallLook; 3]>),
    ) -> Self {
        let doc = reader.doc;
        let group_shape = val_case(reader, node, "shape", BAR_SHAPE).unwrap_or_default();
        let series: Vec<NodeId> = doc
            .child_elements(node)
            .filter(|&n| doc.is(n, C, "ser"))
            .collect();
        let shapes = series
            .into_iter()
            .map(|ser| val_case(reader, ser, "shape", BAR_SHAPE).unwrap_or(group_shape))
            .collect();
        let gap_depth = read_gap_depth(reader, node);
        Self {
            gap_depth,
            shapes,
            view: view.and_then(|view| WrittenView::read(reader, view)),
            walls: walls.map(Box::new),
        }
    }

    /// The drawn group of these 3-D columns of `direction` and `grouping`, with the gap width
    /// `gap` and overlap `overlap`, on a target that draws 3-D columns (`rules`), or why it is
    /// not one: [`ChartReason::OtherGroup`] for another form.
    pub(super) fn drawn(
        &self,
        (direction, grouping): (BarDirection, BarGrouping),
        (gap, overlap): (i64, i64),
        rules: PlotRules,
    ) -> Result<ChartGroup, ChartReason> {
        let (stacking, depth_series) = resolve_bar_3d_grouping(grouping, overlap, rules);
        let horizontal = direction == BarDirection::Horizontal;
        let shaped = self.shapes.iter().all(|&shape| shape == BarShape::Box)
            || stacking == Some(BarStacking::Clustered);
        let drawn = rules.draws_columns_3d()
            && shaped
            && (!horizontal || rules.draws_horizontal_bars())
            && (!depth_series || (!horizontal && rules.draws_style_look()));
        let view = self
            .view
            .and_then(|view| view.seen(rules.missing_view_degrees()));
        // quirk: ChartColumns3D::Picture (src/quirks.rs)
        match (view, stacking, &self.walls) {
            (Some(view), Some(stacking), Some(walls)) if drawn => Ok(ChartGroup::Columns3D {
                horizontal,
                gap,
                gap_depth: self.gap_depth,
                stacking,
                depth_series,
                view,
                walls: walls.clone(),
                shapes: self.shapes.clone(),
            }),
            _ => Err(ChartReason::OtherGroup),
        }
    }
}

/// Resolves `grouping` and `overlap` of a 3-D bar chart into `(stacking, depth_series)`.
fn resolve_bar_3d_grouping(
    grouping: BarGrouping,
    overlap: i64,
    rules: PlotRules,
) -> (Option<BarStacking>, bool) {
    let raw = match grouping {
        BarGrouping::Clustered if overlap == 0 => Some((BarStacking::Clustered, false)),
        BarGrouping::Standard if overlap == 0 => Some((BarStacking::Clustered, true)),
        BarGrouping::Stacked if overlap == 0 || overlap == PERCENT => {
            Some((BarStacking::Stacked, false))
        }
        BarGrouping::PercentStacked if overlap == 0 || overlap == PERCENT => {
            Some((BarStacking::PercentStacked, false))
        }
        _ => None,
    };
    match raw {
        Some((s, depth)) => (rules.bar_stacking(Some(s)).ok(), depth),
        None => (None, false),
    }
}

impl WrittenView {
    /// Reads the view `node`, returning `None` when `c:hPercent` or `c:perspective` is out of
    /// range.
    fn read(reader: &mut PartReader, node: NodeId) -> Option<Self> {
        let right_angle =
            Flag::of(reader.doc, node, "rAngAx").reads_on(reader.missing_chart_flags(), false);
        let has_perspective = reader.doc.child(node, C, "perspective").is_some();
        let mut angle = |name: &str| read_value(reader, node, name, |v| v.parse::<i64>().ok());
        let (tilt, turn) = (angle("rotX"), angle("rotY"));
        let perspective = if right_angle {
            None
        } else if has_perspective {
            let p = angle("perspective")?;
            (0..=CHART_VIEW_LARGEST_PERSPECTIVE)
                .contains(&p)
                .then_some(p)?;
            Some(p)
        } else {
            Some(CHART_VIEW_DEFAULT_PERSPECTIVE)
        };
        let depth = read_value(
            reader,
            node,
            "depthPercent",
            f_office_drawingml::chart_percent,
        )
        .unwrap_or(CHART_DEPTH_PERCENT);
        let height_percent = if reader.doc.child(node, C, "hPercent").is_some() {
            let hp = read_value(reader, node, "hPercent", f_office_drawingml::chart_percent)?;
            (CHART_HEIGHT_PERCENTS.0..=CHART_HEIGHT_PERCENTS.1)
                .contains(&hp)
                .then_some(hp)?;
            Some(hp)
        } else {
            None
        };
        Some(Self {
            tilt,
            turn,
            depth,
            height_percent,
            perspective,
        })
    }

    /// Resolves omitted tilt/turn defaults via `missing` (from `ChartViewAngles`) and checks
    /// angle and depth ranges. Right-angle views allow `rotX` and `rotY` in `0..=90`; perspective
    /// views allow `rotX` in `0..=90` and `rotY` in the front hemisphere (`0..=90` or `270..=360`).
    fn seen(self, missing: (i64, i64)) -> Option<ColumnView> {
        let (tilt, turn) = (
            self.tilt.unwrap_or(missing.0),
            self.turn.unwrap_or(missing.1),
        );
        let tilt_ok = (0..=LARGEST_ANGLE).contains(&tilt);
        let turn_ok = if self.perspective.is_some() {
            (0..=LARGEST_ANGLE).contains(&turn)
                || (THREE_QUARTER_TURN_DEGREES..=FULL_TURN_DEGREES).contains(&turn)
        } else {
            (0..=LARGEST_ANGLE).contains(&turn)
        };
        (tilt_ok
            && turn_ok
            && (CHART_DEPTH_PERCENTS.0..=CHART_DEPTH_PERCENTS.1).contains(&self.depth))
        .then_some(ColumnView {
            tilt,
            turn,
            depth: self.depth,
            height_percent: self.height_percent,
            perspective: self.perspective,
        })
    }
}

/// Reads the floor and walls of `chart` (`c:floor`, `c:sideWall`, and `c:backWall`) as solid
/// fills and solid outlines, returning `None` when any wall writes an unsupported fill or line
/// kind (gradient, pattern, picture, group fill, non-solid dash, compound line, or a line
/// without an explicit solid fill or `a:noFill`).
pub(super) fn read_walls(doc: &Document, chart: NodeId) -> Option<[WallLook; 3]> {
    Some([
        read_wall(doc, chart, "floor")?,
        read_wall(doc, chart, "sideWall")?,
        read_wall(doc, chart, "backWall")?,
    ])
}

/// Reads one 3-D wall child (`name`) of `chart`, or `None` if it uses an unsupported fill or line.
fn read_wall(doc: &Document, chart: NodeId, name: &str) -> Option<WallLook> {
    let is_floor = name == "floor";
    let Some(props) = doc
        .child(chart, C, name)
        .and_then(|wall| doc.child(wall, C, "spPr"))
    else {
        return Some(WallLook {
            default_line: is_floor,
            ..WallLook::default()
        });
    };
    let unsupported_fill = doc.child_elements(props).any(|n| {
        ["gradFill", "pattFill", "blipFill", "grpFill"]
            .iter()
            .any(|kind| doc.is(n, A, kind))
    });
    if unsupported_fill {
        return None;
    }
    let fill = match doc.child(props, A, "solidFill") {
        Some(solid) => Some(DrawColor::read(doc, solid, &mut Warnings::new())?),
        None => None,
    };
    let (line, default_line) = match doc.child(props, A, "ln") {
        None => (None, is_floor),
        Some(ln) if doc.child(ln, A, "noFill").is_some() => (None, false),
        Some(ln) => {
            let unsupported_line = doc.child(ln, A, "solidFill").is_none()
                || doc.child(ln, A, "gradFill").is_some()
                || doc.child(ln, A, "pattFill").is_some()
                || doc.child(ln, A, "custDash").is_some()
                || doc
                    .child(ln, A, "prstDash")
                    .and_then(|d| doc.attribute(d, None, "val"))
                    .is_some_and(|v| v != "solid")
                || doc.attribute(ln, None, "cmpd").is_some_and(|v| v != "sng");
            if unsupported_line {
                return None;
            }
            (
                Some(ShapeLook::read_line(doc, Some(props), &mut Warnings::new())),
                false,
            )
        }
    };
    Some(WallLook {
        fill,
        line,
        default_line,
    })
}

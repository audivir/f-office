//! The 3-D bar groups of a chart part (`c:bar3DChart`, ECMA-376 Part 1, 21.2.2.15): what a 3-D
//! group adds to a bar group as the part writes it, and the drawn cases of clustered, stacked, and
//! 100%-stacked columns of box shape and clustered columns of the other shapes, seen with
//! right-angle axes, that a target whose plot rules draw them ([`PlotRules::draws_columns_3d`])
//! draws.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::ShapeLook;
use f_office_units::scale::{DEGREE, FULL_TURN, PERCENT, QUARTER_TURN};
use f_office_warnings::Warnings;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use super::{
    BarDirection, BarGrouping, BarStacking, ChartGroup, ChartReason, Flag, PlotRules, read_value,
    val_case,
};
use crate::ns::{A, C};
use crate::params::{
    CHART_DEPTH_PERCENT, CHART_DEPTH_PERCENTS, CHART_GAP_DEPTH, CHART_HEIGHT_PERCENTS,
    CHART_LARGEST_GAP, CHART_VIEW_DEFAULT_PERSPECTIVE, CHART_VIEW_LARGEST_PERSPECTIVE,
};
use crate::reader::PartReader;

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
        let gap_depth = read_value(reader, node, "gapDepth", f_office_drawingml::chart_percent)
            .filter(|gap| (0..=CHART_LARGEST_GAP).contains(gap))
            .unwrap_or(CHART_GAP_DEPTH);
        Self {
            gap_depth,
            shapes,
            view: view.and_then(|view| WrittenView::read(reader, view)),
            walls: walls.map(Box::new),
        }
    }

    /// The drawn group of these 3-D columns of `direction` and `grouping`, with the gap width
    /// `gap` and overlap `overlap`, on a target that draws 3-D columns (`rules`), or why it is
    /// not one: [`ChartReason::OtherGroup`] for another form. Columns of a shape other than a
    /// box are drawn clustered and upright only.
    pub(super) fn drawn(
        &self,
        (direction, grouping): (BarDirection, BarGrouping),
        (gap, overlap): (i64, i64),
        rules: PlotRules,
    ) -> Result<ChartGroup, ChartReason> {
        let raw_stacking = match grouping {
            BarGrouping::Clustered if overlap == 0 => Some(BarStacking::Clustered),
            BarGrouping::Stacked if overlap == 0 || overlap == PERCENT => {
                Some(BarStacking::Stacked)
            }
            BarGrouping::PercentStacked if overlap == 0 || overlap == PERCENT => {
                Some(BarStacking::PercentStacked)
            }
            _ => None,
        };
        let stacking = raw_stacking.and_then(|s| rules.bar_stacking(Some(s)).ok());
        let horizontal = direction == BarDirection::Horizontal;
        let boxes = self.shapes.iter().all(|&shape| shape == BarShape::Box);
        let right_angle = self.view.is_some_and(|v| v.perspective.is_none());
        let shaped =
            boxes || (right_angle && !horizontal && stacking == Some(BarStacking::Clustered));
        let drawn =
            rules.draws_columns_3d() && shaped && (!horizontal || rules.draws_horizontal_bars());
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
                view,
                walls: walls.clone(),
                shapes: self.shapes.clone(),
            }),
            _ => Err(ChartReason::OtherGroup),
        }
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

    /// Resolves omitted tilt/turn defaults and checks angle and depth ranges.
    ///
    /// For right-angle axes (`perspective: None`), omitted `rotX`/`rotY` take `missing` and both
    /// must lie in `0..=90`. For perspective axes (`perspective: Some(_)`), Word defaults omitted
    /// `rotX`/`rotY` to `(0, 0)`, `rotX` lies in `0..=90`, and `rotY` lies in the front
    /// hemisphere (`0..=90` or `270..=360`).
    fn seen(self, missing: (i64, i64)) -> Option<ColumnView> {
        let (default_tilt, default_turn) = if self.perspective.is_some() {
            (0, 0)
        } else {
            missing
        };
        let (tilt, turn) = (
            self.tilt.unwrap_or(default_tilt),
            self.turn.unwrap_or(default_turn),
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
    let Some(props) = doc
        .child(chart, C, name)
        .and_then(|wall| doc.child(wall, C, "spPr"))
    else {
        return Some(WallLook::default());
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
    let line = match doc.child(props, A, "ln") {
        None => None,
        Some(ln) if doc.child(ln, A, "noFill").is_some() => None,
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
            Some(ShapeLook::read_line(doc, Some(props), &mut Warnings::new()))
        }
    };
    Some(WallLook { fill, line })
}

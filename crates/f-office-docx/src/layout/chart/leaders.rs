//! The leader lines of a drawn chart's moved data labels: the line of a pie's label from its
//! slice ([`super::pie`]), and the line of a bar's, column's or line point's label from its bar or
//! point ([`bar_leader_points`]), each in the look of the labels' leader lines
//! ([`Layout::leader_items`]).

use f_office_drawingml::custom::circle_arc;
use f_office_paint::{Item, Point, stroke};
use f_office_units::scale::FULL_TURN;
use f_office_units::{Edges, Length};

use super::{LabelLines, path};
use crate::chart::LeaderLines;
use crate::layout::Layout;
use crate::layout::decisions::{self, SolidPaint};
use crate::params::{CHART_LEADER_BEND, CHART_LEADER_COLOR, MAX_CHART_LINE_DASHES};

/// One annular slice of a doughnut ring used to test whether a moved data label sits over its own
/// slice (suppressing its leader line).
#[derive(Clone, Copy)]
pub(super) struct AnnularSlice {
    pub(super) center: Point,
    pub(super) inner: Length,
    pub(super) outer: Length,
    pub(super) start_angle: i64,
    pub(super) swing: i64,
}

/// Geometry that suppresses a moved label's leader line when the label box sits over it.
#[derive(Clone, Copy)]
pub(super) enum LeaderBlocker {
    /// No area blocker (e.g. a line, scatter, or bubble point).
    None,
    /// A bar or 3-D column front rectangle.
    Box(Edges<Length>),
    /// A doughnut ring's annular slice.
    Annulus(AnnularSlice),
}

/// The leader line of a moved data label of a bar, column, line, or doughnut chart: the look of
/// its series' leader lines, where it starts, and the area that suppresses the line when the
/// label overlaps it.
#[derive(Clone, Copy)]
pub(super) struct LabelLeader<'a> {
    /// The look of the series' leader lines.
    pub(super) lines: &'a LeaderLines,
    /// Where the line starts: the middle of a bar's or column's outer end, a line chart's point,
    /// or a doughnut slice's midpoint arc.
    pub(super) start: Point,
    /// The area that suppresses the leader line when overlapped by the moved label box.
    pub(super) blocker: LeaderBlocker,
}

impl<'a> LabelLeader<'a> {
    pub(super) const fn point(lines: &'a LeaderLines, start: Point) -> Self {
        Self {
            lines,
            start,
            blocker: LeaderBlocker::None,
        }
    }

    pub(super) const fn bar(lines: &'a LeaderLines, start: Point, bar: Edges<Length>) -> Self {
        Self {
            lines,
            start,
            blocker: LeaderBlocker::Box(bar),
        }
    }

    pub(super) const fn doughnut(
        lines: &'a LeaderLines,
        start: Point,
        slice: AnnularSlice,
    ) -> Self {
        Self {
            lines,
            start,
            blocker: LeaderBlocker::Annulus(slice),
        }
    }
}

/// The text box of an upright data label whose first baseline starts at `place`, whose
/// `line_count` lines are `width` wide on lines of `lines`, in a box with the insets `insets`:
/// across from the lines' left side less the left inset to their right side plus the right
/// inset, and down from the face's top above the first baseline less the top inset to the
/// rest of its win line below the last baseline plus the bottom inset, the baselines a single
/// line apart. `None` when a length overflows.
pub(super) fn label_text_box(
    place: (Length, Length),
    (width, line_count): (Length, i64),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<Edges<Length>> {
    let last = place.1 + lines.single_line.checked_mul(line_count - 1)?;
    Some(Edges {
        left: place.0 - insets.left,
        top: place.1 - lines.top - insets.top,
        right: place.0 + width + insets.right,
        bottom: last + (lines.line - lines.top) + insets.bottom,
    })
}

/// The points of the leader line from `start` to a moved data label whose text box is
/// `label`, of a bar or column whose box is `bar` (`None` for a point of a line chart); or
/// `None` when the target draws no line.
///
/// When the start lies more than [`CHART_LEADER_BEND`] left or right of the box, the line ends
/// at the middle of the box's side that faces it, and its last piece runs level from a bend
/// [`CHART_LEADER_BEND`] out from that side. Else, when the start lies more than
/// [`CHART_LEADER_BEND`] above or below the box, it runs straight to the middle of the box's top
/// or bottom. A start nearer than that on both ways gets no line, and so does a label whose box
/// meets the bar's.
pub(super) fn bar_leader_points(
    start: Point,
    label: Edges<Length>,
    bar: Option<Edges<Length>>,
) -> Option<Vec<Point>> {
    if bar.is_some_and(|bar| boxes_meet(label, bar)) {
        return None;
    }
    let middle = Point {
        x: label.left + (label.right - label.left).div_toward_zero(2),
        y: label.top + (label.bottom - label.top).div_toward_zero(2),
    };
    let beside = |side: Length, out: Length| {
        let end = Point {
            x: side,
            y: middle.y,
        };
        let bend = Point {
            x: side + out,
            y: middle.y,
        };
        vec![start, bend, end]
    };
    if start.x < label.left - CHART_LEADER_BEND {
        return Some(beside(label.left, -CHART_LEADER_BEND));
    }
    if start.x > label.right + CHART_LEADER_BEND {
        return Some(beside(label.right, CHART_LEADER_BEND));
    }
    let straight = |y: Length| vec![start, Point { x: middle.x, y }];
    if start.y < label.top - CHART_LEADER_BEND {
        return Some(straight(label.top));
    }
    if start.y > label.bottom + CHART_LEADER_BEND {
        return Some(straight(label.bottom));
    }
    None
}

/// Whether the boxes `one` and `other` overlap in an area: each reaches past the other's near
/// side on both ways.
fn boxes_meet(one: Edges<Length>, other: Edges<Length>) -> bool {
    one.left < other.right
        && other.left < one.right
        && one.top < other.bottom
        && other.top < one.bottom
}

/// Whether `label` is blocked by the doughnut slice `slice` centered around `start`: either any
/// corner of `label` lies inside the annular sector `(inner..=outer, start_angle..=start_angle +
/// swing)` or `label` intersects the ring-thickness disc centered at `start` (radius `(outer -
/// inner) / 2`).
fn label_meets_annulus(label: Edges<Length>, start: Point, slice: AnnularSlice) -> bool {
    if slice.swing <= 0 {
        return false;
    }
    let half_band = (slice.outer - slice.inner).div_toward_zero(2);
    if rect_meets_disc(label, start, half_band) {
        return true;
    }
    let origin = Point {
        x: Length::ZERO,
        y: Length::ZERO,
    };
    let Some((ray0, _)) = circle_arc(origin, slice.outer, [slice.start_angle, 0]) else {
        return false;
    };
    let Some((ray1, _)) = circle_arc(origin, slice.outer, [slice.start_angle + slice.swing, 0])
    else {
        return false;
    };
    let r_in = i128::from(slice.inner.units());
    let r_out = i128::from(slice.outer.units());
    let r_in2 = r_in * r_in;
    let r_out2 = r_out * r_out;
    let (ax, ay) = (i128::from(ray0.x.units()), i128::from(ray0.y.units()));
    let (bx, by) = (i128::from(ray1.x.units()), i128::from(ray1.y.units()));
    for x in [label.left, label.right] {
        for y in [label.top, label.bottom] {
            let dx = i128::from((x - slice.center.x).units());
            let dy = i128::from((y - slice.center.y).units());
            let r2 = dx * dx + dy * dy;
            if r2 < r_in2 || r2 > r_out2 {
                continue;
            }
            let in_angle = if slice.swing >= FULL_TURN {
                true
            } else if slice.swing <= FULL_TURN / 2 {
                ax * dy - ay * dx >= 0 && dx * by - dy * bx >= 0
            } else {
                !(bx * dy - by * dx > 0 && dx * ay - dy * ax > 0)
            };
            if in_angle {
                return true;
            }
        }
    }
    false
}

/// Whether `rect` meets the open disc of radius `radius` around `center`.
fn rect_meets_disc(rect: Edges<Length>, center: Point, radius: Length) -> bool {
    if radius <= Length::ZERO {
        return false;
    }
    let across = i128::from(
        (rect.left - center.x)
            .max(Length::ZERO)
            .max(center.x - rect.right)
            .units(),
    );
    let down = i128::from(
        (rect.top - center.y)
            .max(Length::ZERO)
            .max(center.y - rect.bottom)
            .units(),
    );
    let r = i128::from(radius.units());
    across * across + down * down < r * r
}

impl Layout<'_> {
    /// The items of the leader line of `leader` to a moved data label whose text box is
    /// `label` ([`bar_leader_points`]), in the look of its leader lines, `default_width` wide
    /// when they write no line; none when the target draws no line or a length overflows.
    pub(super) fn label_leader_items(
        &self,
        leader: LabelLeader<'_>,
        label: Edges<Length>,
        default_width: Length,
    ) -> Vec<Item> {
        let bar = match leader.blocker {
            LeaderBlocker::None => None,
            LeaderBlocker::Box(bar) => Some(bar),
            LeaderBlocker::Annulus(slice) => {
                if label_meets_annulus(label, leader.start, slice) {
                    return Vec::new();
                }
                None
            }
        };
        bar_leader_points(leader.start, label, bar)
            .and_then(|points| self.leader_items(leader.lines, &points, default_width))
            .unwrap_or_default()
    }

    /// The items of a leader line through `points` in the look of `lines`: the line of their
    /// properties, or `default_width` in [`CHART_LEADER_COLOR`] when they write none, with
    /// flat ends and round bends, in their preset dash; none for a line without a fill.
    pub(super) fn leader_items(
        &self,
        lines: &LeaderLines,
        points: &[Point],
        default_width: Length,
    ) -> Option<Vec<Item>> {
        let (paint, width) = match &lines.look {
            None => (SolidPaint::opaque(CHART_LEADER_COLOR), default_width),
            Some(look) => {
                let Some((rgb, alpha, width)) = look.line(&self.shaper.theme().shapes) else {
                    return Some(Vec::new());
                };
                (
                    decisions::translucent_paint(&self.context.quirks, (rgb, alpha)),
                    width,
                )
            }
        };
        let half = width.div_toward_zero(2);
        let commands = match lines.dash {
            None => stroke::flat_line(points, half),
            Some(dash) => {
                let pattern = dash
                    .pattern()
                    .iter()
                    .map(|&widths| width.checked_mul(widths))
                    .collect::<Option<Vec<_>>>()?;
                stroke::dashes(
                    points,
                    half,
                    &pattern,
                    stroke::StrokeCap::Flat,
                    MAX_CHART_LINE_DASHES,
                )?
            }
        };
        Some(vec![paint.layered_item(path(commands, paint.color))])
    }
}

#[cfg(test)]
mod tests {
    use super::{bar_leader_points, label_text_box};
    use crate::layout::chart::LabelLines;
    use crate::params::CHART_LEADER_BEND;
    use f_office_paint::Point;
    use f_office_units::{Edges, Length};

    fn pt(value: i64) -> Length {
        Length::from_units(value * Length::UNITS_PER_POINT)
    }

    #[test]
    fn bar_leader_points_picks_side_bend_straight_vertical_or_none() {
        let label = Edges {
            left: pt(100),
            top: pt(50),
            right: pt(120),
            bottom: pt(60),
        };
        let bend = CHART_LEADER_BEND;
        // Start more than CHART_LEADER_BEND right of box -> 3-point bent line to right middle.
        let right_start = Point {
            x: label.right + bend + pt(1),
            y: pt(100),
        };
        assert_eq!(
            bar_leader_points(right_start, label, None),
            Some(vec![
                right_start,
                Point {
                    x: label.right + bend,
                    y: pt(55),
                },
                Point {
                    x: label.right,
                    y: pt(55),
                },
            ])
        );
        // Start more than CHART_LEADER_BEND left of box -> 3-point bent line to left middle.
        let left_start = Point {
            x: label.left - bend - pt(1),
            y: pt(10),
        };
        assert_eq!(
            bar_leader_points(left_start, label, None),
            Some(vec![
                left_start,
                Point {
                    x: label.left - bend,
                    y: pt(55),
                },
                Point {
                    x: label.left,
                    y: pt(55),
                },
            ])
        );
        // Start at exact bend distance right, and more than bend below -> straight to bottom middle.
        let below_start = Point {
            x: label.right + bend,
            y: label.bottom + bend + pt(1),
        };
        assert_eq!(
            bar_leader_points(below_start, label, None),
            Some(vec![
                below_start,
                Point {
                    x: pt(110),
                    y: label.bottom,
                },
            ])
        );
        // Start above by more than bend -> straight to top middle.
        let above_start = Point {
            x: pt(110),
            y: label.top - bend - pt(1),
        };
        assert_eq!(
            bar_leader_points(above_start, label, None),
            Some(vec![
                above_start,
                Point {
                    x: pt(110),
                    y: label.top,
                },
            ])
        );
        // Start at exact bend distance on both axes -> no line.
        let near = Point {
            x: label.right + bend,
            y: label.bottom + bend,
        };
        assert_eq!(bar_leader_points(near, label, None), None);
    }

    #[test]
    fn bar_leader_points_skips_only_when_label_box_overlaps_bar_area() {
        let label = Edges {
            left: pt(100),
            top: pt(50),
            right: pt(120),
            bottom: pt(60),
        };
        let start = Point {
            x: pt(140),
            y: pt(55),
        };
        let overlapping_bar = Edges {
            left: pt(119),
            top: pt(40),
            right: pt(160),
            bottom: pt(100),
        };
        assert_eq!(bar_leader_points(start, label, Some(overlapping_bar)), None);
        // Touching at the box edge has zero overlap area and still draws the leader line.
        let touching_bar = Edges {
            left: pt(120),
            top: pt(40),
            right: pt(160),
            bottom: pt(100),
        };
        assert!(bar_leader_points(start, label, Some(touching_bar)).is_some());
    }

    #[test]
    fn label_text_box_spans_multi_line_win_box_plus_insets() {
        let lines = LabelLines {
            size: pt(10),
            line: pt(12),
            top: pt(9),
            dot_top: pt(9),
            single_top: pt(11),
            single_line: pt(14),
            taller_line: pt(14),
        };
        let insets = Edges {
            left: pt(3),
            top: pt(2),
            right: pt(3),
            bottom: pt(2),
        };
        let box_rect = label_text_box((pt(10), pt(30)), (pt(20), 2), (insets, lines)).unwrap();
        assert_eq!(
            box_rect,
            Edges {
                left: pt(7),
                top: pt(19),
                right: pt(33),
                bottom: pt(49),
            }
        );
    }

    #[test]
    fn label_meets_annulus_blocks_corner_in_slice_and_start_disc_only() {
        use super::{AnnularSlice, label_meets_annulus};
        use f_office_units::scale::{DEGREE, QUARTER_TURN};

        let center = Point {
            x: pt(200),
            y: pt(200),
        };
        // Quarter-ring slice from 0 deg (top) to 90 deg (right), r in [60, 100], half_band = 20.
        let slice = AnnularSlice {
            center,
            inner: pt(60),
            outer: pt(100),
            start_angle: -QUARTER_TURN,
            swing: QUARTER_TURN,
        };
        let start = Point {
            x: pt(257),
            y: pt(143),
        };
        // Label with bottom-left corner at (270, 150) -> r = sqrt(70^2 + 50^2) = 86 in [60, 100].
        let inside_corner = Edges {
            left: pt(270),
            top: pt(130),
            right: pt(310),
            bottom: pt(150),
        };
        assert!(label_meets_annulus(inside_corner, start, slice));
        // Label completely outside outer radius (min corner r = sqrt(80^2 + 70^2) = 106 > 100).
        let outside = Edges {
            left: pt(280),
            top: pt(110),
            right: pt(320),
            bottom: pt(130),
        };
        assert!(!label_meets_annulus(outside, start, slice));
        // Wide label straddling a thin ring right near `start` (within half_band = 20): blocked.
        let near_start = Edges {
            left: pt(220),
            top: pt(115),
            right: pt(320),
            bottom: pt(135),
        };
        assert!(label_meets_annulus(near_start, start, slice));
        // Wide label straddling the thin ring far from `start` with all 4 corners outside [60, 100]: clear.
        let thin_slice = AnnularSlice {
            center,
            inner: pt(90),
            outer: pt(110),
            start_angle: -QUARTER_TURN,
            swing: 120 * DEGREE,
        };
        let straddle_far = Edges {
            left: pt(260),
            top: pt(210),
            right: pt(330),
            bottom: pt(225),
        };
        let thin_start = Point {
            x: pt(286),
            y: pt(150),
        };
        assert!(!label_meets_annulus(straddle_far, thin_start, thin_slice));
        // Reflex slice (> 180 deg) blocks a corner inside the reflex span and clears one outside.
        let reflex = AnnularSlice {
            center,
            inner: pt(60),
            outer: pt(100),
            start_angle: 0,
            swing: 240 * DEGREE,
        };
        let in_reflex = Edges {
            left: pt(120),
            top: pt(190),
            right: pt(140),
            bottom: pt(210),
        };
        assert!(label_meets_annulus(
            in_reflex,
            Point {
                x: pt(200),
                y: pt(280)
            },
            reflex
        ));
    }
}

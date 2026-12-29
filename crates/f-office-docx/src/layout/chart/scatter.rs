//! The x axis of a drawn scatter chart, on a target whose quirk `ChartScatter` is `Drawn`: its
//! units from the frame's width, the plot area's right edge, the places across of its values,
//! its tick marks and its labels; and the clip of its series' lines. The scatter chart takes the plot area, the value axis and the
//! value labels of its line chart twin, the line chart of its y values in the same frame.

use f_office_paint::{GroupClip, Item, Rgb};
use f_office_units::{Edges, Length};

use super::steps::UnitRoom;
use super::{LabelLines, ValueAxis, category_props};
use crate::chart::{
    ChartGroup, Columns, Decimal, LabelFormat, LegendPlace, PlotPlace, SetScale, ValueLabels,
};
use crate::layout::Layout;
use crate::params::{
    CHART_BAR_BOX_END, CHART_LINES_OUTER_GAP, CHART_PLOT_RIGHT, CHART_SCATTER_CLIP_ROOM,
};
use crate::props::RunProps;

/// The x values that an x axis runs over for the points' x values `x_values`, and its scale from
/// what it sets, `scale`: points at 0 alone end the axis at 1, and a chart without an x value has
/// the axis of the value 1.
fn filled_across(x_values: &[Vec<Option<Decimal>>], scale: SetScale) -> (Vec<Decimal>, SetScale) {
    const ONE: Decimal = Decimal {
        digits: 1,
        exponent: 0,
    };
    let mut shown: Vec<Decimal> = x_values.iter().flatten().copied().flatten().collect();
    if shown.is_empty() {
        shown.push(ONE);
        return (shown, scale);
    }
    let max = if shown.iter().all(|x| x.digits == 0) {
        scale.max.or(Some(ONE))
    } else {
        scale.max
    };
    (shown, SetScale { max, ..scale })
}

/// The label format of the x axis of `chart`, General with every digit where it has none.
fn x_format(chart: &Columns) -> LabelFormat {
    (chart.x_format.clone()).unwrap_or_else(LabelFormat::all_digits)
}

impl Layout<'_> {
    /// The x axis of a scatter or bubble chart whose series' x values are `x_values`, in its
    /// frame `frame`, and the adjusted `(plot.left, plot.right)` edges from `plot`, its line
    /// chart twin's. For bubble charts (`bubble_scale = Some(scale)`), the x values are padded
    /// outward by half the bubble diameter share before computing automatic bounds without extra
    /// headroom. When `x_axis.crossing > x_axis.low` and `value_labels` are `Shown` (`nextTo`),
    /// the Y-axis labels move inside the plot next to `x_axis.crossing`, so `plot.left` expands
    /// to `frame.left + CHART_PLOT_RIGHT + first_x_label / 2` (plus left axis title / legend).
    pub(super) fn x_axis(
        &mut self,
        chart: &Columns,
        (x_values, x_scale, bubble_scale): (&[Vec<Option<Decimal>>], SetScale, Option<u32>),
        (frame, plot): (Edges<Length>, Edges<Length>),
    ) -> Option<(ValueAxis, Length, Length)> {
        let props = category_props(chart, chart.label_size);
        let zero = self.chart_text(&props, "0")?.width();
        let manual_inner = matches!(chart.plot_place, PlotPlace::Manual(layout) if layout.inner);
        let (shown, x_scale) = filled_across(x_values, x_scale);
        let unit = UnitRoom::of(zero, shown.iter().copied());
        let span = manual_inner.then(|| plot.right - plot.left);
        let most = self.most_units(chart, frame, (span, unit))?;
        let shown = shown.iter().copied();
        let mut axis = match bubble_scale {
            Some(scale) => ValueAxis::over_bubble(shown, x_scale, most, scale)?,
            None => ValueAxis::over(shown, x_scale, most)?,
        };
        let crosses = chart.scatter_cross_between;
        axis.cross(crosses.y_crossing, crosses.y_between);
        let right = self.scatter_plot_right(chart, &props, &axis, (frame, plot), manual_inner)?;
        let left = self.scatter_plot_left(chart, &props, &axis, (frame, plot), manual_inner)?;
        let set = x_scale.major_unit.is_some();
        let axis = self.spaced_steps(axis, &props, (right - left, set))?;
        Some((axis, left, right))
    }

    fn scatter_left_legend(&mut self, chart: &Columns, frame: Edges<Length>) -> Option<Length> {
        if chart.legend_reserves_room() && chart.legend == Some(LegendPlace::Left) {
            let legend = self.legend_lines(chart)?;
            self.side_legend(chart, legend, frame)
        } else {
            Some(Length::ZERO)
        }
    }

    /// The left edge of the plot area without value labels at its left, past the legend, and past
    /// the y axis' title unless `turned` moves it to the right.
    fn scatter_left_chrome(
        &mut self,
        chart: &Columns,
        turned: bool,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let value_title = if turned {
            Length::ZERO
        } else {
            self.left_axis_title_room(chart, false, frame)?
        };
        Some(frame.left + CHART_PLOT_RIGHT + value_title + self.scatter_left_legend(chart, frame)?)
    }

    /// The room at the right of the plot area `plot` of the line chart twin that a y axis which
    /// turns away ([`super::y_turns_away`]) takes beyond the twin's: that of its title, and of its
    /// labels next to it, which the twin has at the left.
    fn turned_right_room(
        &mut self,
        chart: &Columns,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if chart.axis_forms.value_labels == ValueLabels::Shown {
            return Some(plot.left - self.scatter_left_chrome(chart, true, frame)?);
        }
        self.turned_title_room(chart, frame)
    }

    /// The room that value labels at the right by `c:tickLblPos` take from the plot area `plot` of
    /// the line chart twin, beyond the edge of a plot area without them.
    fn value_labels_right_room(
        &mut self,
        chart: &Columns,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if chart.axis_forms.value_labels != ValueLabels::High {
            return Some(Length::ZERO);
        }
        let beside = matches!(
            chart.legend,
            Some(LegendPlace::Right | LegendPlace::TopRight)
        );
        let legend = if chart.legend_reserves_room() && beside {
            let legend = self.legend_lines(chart)?;
            self.side_legend(chart, legend, frame)?
        } else {
            Length::ZERO
        };
        let title = self.secondary_axis_title_room(chart, frame)?;
        Some((frame.right - CHART_PLOT_RIGHT - title - legend - plot.right).max(Length::ZERO))
    }

    fn x_label_half_width(
        &mut self,
        props: &RunProps,
        label: (&LabelFormat, Decimal),
    ) -> Option<Length> {
        let (written, _) = self.written_text(props, label)?;
        Some(written.room().div_toward_zero(2))
    }

    /// The left and right edges `ends` of a scatter or bubble chart's plot area in `frame`, moved
    /// for an `inner` box that the file places so that the last label of the x axis fits: its right
    /// edge lies half that label and [`CHART_BAR_BOX_END`] inside the frame, as one of horizontal
    /// bars does. The box keeps its width while the labels of the y axis fit at its left.
    pub(super) fn placed_ends(
        &mut self,
        chart: &Columns,
        (axis, x_axis): (&ValueAxis, &ValueAxis),
        frame: Edges<Length>,
        ends: (Length, Length),
    ) -> Option<(Length, Length)> {
        let placed = matches!(chart.plot_place, PlotPlace::Manual(layout) if layout.inner);
        if !placed || chart.axis_forms.category_hidden {
            return Some(ends);
        }
        let props = category_props(chart, chart.label_size);
        let last = self.last_x_label_half_width(chart, &props, x_axis)?;
        let labels_left = super::vertical_value_label_side(chart)
            == super::ValueLabelSide::LeftEdge
            && (chart.axis_forms.value_labels == ValueLabels::Low || x_axis.crossing_at_start());
        let first = if labels_left && !chart.axis_forms.value_labels.absent() {
            frame.left + CHART_LINES_OUTER_GAP + self.left_labels_room(chart, axis)?
        } else {
            frame.left
        };
        super::clamp_span(ends, (first, frame.right - CHART_BAR_BOX_END - last))
    }

    /// Half the width of the label at the right end of the x axis `axis`.
    fn last_x_label_half_width(
        &mut self,
        chart: &Columns,
        props: &RunProps,
        axis: &ValueAxis,
    ) -> Option<Length> {
        let last = if axis.reversed {
            axis.low
        } else {
            axis.label(axis.steps)?
        };
        self.x_label_half_width(props, (&x_format(chart).of_end_room(), last))
    }

    fn scatter_plot_right(
        &mut self,
        chart: &Columns,
        props: &RunProps,
        axis: &ValueAxis,
        (frame, plot): (Edges<Length>, Edges<Length>),
        manual_inner: bool,
    ) -> Option<Length> {
        if manual_inner {
            return Some(plot.right);
        }
        let x_half = if chart.axis_forms.category_hidden {
            Length::ZERO
        } else {
            self.last_x_label_half_width(chart, props, axis)?
        };
        // Value labels at the right by `c:tickLblPos` already have their room in the twin.
        let twin = self.value_labels_right_room(chart, plot, frame)?;
        let turned = if super::y_turns_away(chart, axis) {
            self.turned_right_room(chart, plot, frame)?
        } else {
            Length::ZERO
        };
        Some(plot.right - x_half.max(twin + turned) + twin)
    }

    fn scatter_plot_left(
        &mut self,
        chart: &Columns,
        props: &RunProps,
        axis: &ValueAxis,
        (frame, plot): (Edges<Length>, Edges<Length>),
        manual_inner: bool,
    ) -> Option<Length> {
        if manual_inner {
            return Some(plot.left);
        }
        let first_half = if chart.axis_forms.category_hidden {
            Length::ZERO
        } else {
            let left_val = if axis.reversed {
                axis.label(axis.steps)?
            } else {
                axis.low
            };
            self.x_label_half_width(props, (&x_format(chart), left_val))?
        };
        let label_left =
            frame.left + CHART_PLOT_RIGHT + self.scatter_left_legend(chart, frame)? + first_half;
        let turned = super::y_turns_away(chart, axis);
        let edge_left = (self.scatter_left_chrome(chart, turned, frame)?).max(label_left);
        if turned && chart.axis_forms.value_labels != ValueLabels::Shown {
            // The twin has the title at the left.
            let (title, _) = self.axis_title_rooms(chart, frame)?;
            return Some((plot.left - title).max(edge_left));
        }
        if !axis.crossing_at_start() && chart.axis_forms.value_labels == ValueLabels::Shown {
            Some(edge_left)
        } else {
            Some(plot.left.max(edge_left))
        }
    }

    /// The clip inside which a scatter chart's series lines show, and a line chart's on a
    /// target that clips them, for its plot area `plot`: on
    /// the layout device's dots, from the plot area's left edge and top, each rounded down, to
    /// its right edge and bottom, each [`CHART_SCATTER_CLIP_ROOM`] further out and rounded
    /// down. A point at the plot area's left edge shows the right half of its line's round cap.
    pub(super) fn lines_clip(&self, plot: Edges<Length>) -> GroupClip {
        let edges = self.lines_clip_edges(plot);
        GroupClip::rect(edges.left, edges.top, edges.width(), edges.height())
    }

    /// The edges of [`Self::lines_clip`] on the page.
    pub(super) fn lines_clip_edges(&self, plot: Edges<Length>) -> Edges<Length> {
        Edges {
            left: self.device.floor(plot.left),
            top: self.device.floor(plot.top),
            right: self.device.floor(plot.right + CHART_SCATTER_CLIP_ROOM),
            bottom: self.device.floor(plot.bottom + CHART_SCATTER_CLIP_ROOM),
        }
    }

    /// The x axis' major and minor tick marks on its line at `crossing`, when drawn
    /// ([`Columns::ticks`]): major ticks at each label (length [`LabelLines::top_part`]) and
    /// minor ticks at each minor step (length [`LabelLines::minor_tick`]), in the axis line's look.
    pub(super) fn x_ticks(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        plot: Edges<Length>,
        (crossing, at_end): (Length, bool),
    ) -> Vec<Item> {
        if !chart.ticks.category.is_drawn() {
            return Vec::new();
        }
        let Some(lines) = self.label_lines(chart) else {
            return Vec::new();
        };
        let outward_positive = !at_end;
        let mut items = Vec::new();
        if let Some(span) = super::tick_span(
            chart.ticks.category.major,
            crossing,
            lines.top_part(),
            outward_positive,
        ) {
            for value in axis.labels() {
                if let Some(x) = self.place(axis, (plot.left, plot.right), value) {
                    items.extend(self.chart_upright(&chart.axis, span, x));
                }
            }
        }
        let minor_unit = match &chart.group {
            ChartGroup::Scatter { x_scale, .. } => x_scale.minor_unit,
            ChartGroup::Bubble(b) => b.x_scale.minor_unit,
            _ => None,
        };
        if let Some(span) = super::tick_span(
            chart.ticks.category.minor,
            crossing,
            lines.minor_tick(),
            outward_positive,
        ) {
            for value in axis.minor_steps(minor_unit) {
                if let Some(x) = self.place(axis, (plot.left, plot.right), value) {
                    items.extend(self.chart_upright(&chart.axis, span, x));
                }
            }
        }
        items
    }

    /// One label for each value of the axis `axis` across the bottom, in the label format
    /// `format` (General for a scatter chart's x axis), shaped with `props` and colored `color`:
    /// centered by its width on its value's exact place across, with its baseline
    /// [`LabelLines::category_baseline`] below `anchor` (`plot.bottom` when the horizontal axis
    /// sits at the plot's bottom or uses `tickLblPos="low"`, else the crossing height), as a
    /// category label stands. A label wider than the distance between two labels keeps its one
    /// line and its place, over the labels beside it.
    pub(super) fn x_labels(
        &mut self,
        (axis, format, props, color): (&ValueAxis, &LabelFormat, &RunProps, Rgb),
        (plot, anchor, above): (Edges<Length>, Length, bool),
        lines: LabelLines,
    ) -> Option<Vec<Item>> {
        let baseline = if above {
            anchor - lines.category_baseline()? + lines.value_baseline()?.checked_mul(2)?
        } else {
            anchor + lines.category_baseline()?
        };
        let mut items = Vec::new();
        for value in axis.labels() {
            let at = axis.along((plot.left, plot.right), value)?;
            items.extend(self.value_label(props, (format, value), color, |room| {
                Some((at - room.div_toward_zero(2), baseline))
            })?);
        }
        Some(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_the_x_axis_over_the_x_values_that_points_have() {
        let one = Decimal::parse("1");
        let zero = Some(Decimal::ZERO);
        let scale = SetScale::default();
        let to_one = SetScale { max: one, ..scale };
        for (xs, shown, set) in [
            (
                vec![Decimal::parse("7"), None],
                vec![Decimal::parse("7")],
                scale,
            ),
            (vec![zero, zero], vec![zero, zero], to_one),
            (vec![None, None], vec![one], scale),
        ] {
            let shown: Vec<Decimal> = shown.into_iter().flatten().collect();
            assert_eq!(filled_across(&[xs], scale), (shown, set));
        }
    }
}

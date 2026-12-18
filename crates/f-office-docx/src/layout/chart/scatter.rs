//! The x axis of a drawn scatter chart, on a target whose quirk `ChartScatter` is `Drawn`: its
//! units from the frame's width, the plot area's right edge, the places across of its values,
//! its tick marks and its labels; and the clip of its series' lines. The scatter chart takes the plot area, the value axis and the
//! value labels of its line chart twin, the line chart of its y values in the same frame.

use f_office_paint::{GroupClip, Item, Rgb};
use f_office_units::scale::TENTHS;
use f_office_units::{Edges, Length};

use super::{LabelLines, ValueAxis, category_props};
use crate::chart::{
    ChartGroup, Columns, Decimal, LabelFormat, LegendPlace, PlotPlace, SetScale, ValueLabels,
    all_digits,
};
use crate::layout::Layout;
use crate::params::{
    CHART_AXIS_STEPS, CHART_PLOT_RIGHT, CHART_SCATTER_CLIP_ROOM, CHART_SCATTER_FRAME_ROOM,
    CHART_SCATTER_ZERO_SPACING,
};
use crate::props::RunProps;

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
        (x_values, x_scale, bubble_scale): (&[Vec<Decimal>], SetScale, Option<u32>),
        (frame, plot): (Edges<Length>, Edges<Length>),
    ) -> Option<(ValueAxis, Length, Length)> {
        let props = category_props(chart, chart.label_size);
        let zero = self.chart_text(&props, "0")?.width();
        let manual_inner = matches!(chart.plot_place, PlotPlace::Manual(layout) if layout.inner);
        let most = if manual_inner {
            x_units_in_span(plot.right - plot.left, zero)
        } else {
            x_units(frame.right - frame.left, zero)
        };
        let mut axis = match bubble_scale {
            Some(scale) => {
                ValueAxis::over_bubble(x_values.iter().flatten().copied(), x_scale, most, scale)?
            }
            None => ValueAxis::over_xy(x_values.iter().flatten().copied(), x_scale, most)?,
        };
        apply_scatter_y_crossing(&mut axis, chart.scatter_cross_between.y_between);
        let right = self.scatter_plot_right(chart, &props, &axis, (frame, plot), manual_inner)?;
        let left = self.scatter_plot_left(chart, &props, &axis, (frame, plot), manual_inner)?;
        Some((axis, left, right))
    }

    fn scatter_left_chrome(&mut self, chart: &Columns, frame_left: Length) -> Option<Length> {
        let (value_title, _) = self.axis_title_rooms(chart)?;
        let left_legend = if chart.legend_reserves_room() && chart.legend == Some(LegendPlace::Left)
        {
            let legend = self.legend_lines(chart)?;
            self.side_legend(chart, legend)?
        } else {
            Length::ZERO
        };
        Some(frame_left + CHART_PLOT_RIGHT + value_title + left_legend)
    }

    fn scatter_plot_right(
        &mut self,
        chart: &Columns,
        props: &crate::props::RunProps,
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
            let right_val = if axis.reversed {
                axis.low
            } else {
                axis.label(axis.steps)?
            };
            self.chart_text(props, &all_digits(right_val))?
                .width()
                .div_toward_zero(2)
        };
        let y_right =
            if axis.crossing_at_end() && chart.axis_forms.value_labels == ValueLabels::Shown {
                (plot.left - self.scatter_left_chrome(chart, frame.left)?).max(Length::ZERO)
            } else {
                Length::ZERO
            };
        Some(plot.right - x_half.max(y_right))
    }

    fn scatter_plot_left(
        &mut self,
        chart: &Columns,
        props: &crate::props::RunProps,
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
            self.chart_text(props, &all_digits(left_val))?
                .width()
                .div_toward_zero(2)
        };
        let edge_left = self.scatter_left_chrome(chart, frame.left)? + first_half;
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
    /// category label stands. When a label is wider than the distance between two labels, which
    /// these rules do not place, none is drawn.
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
        let spacing = (plot.right - plot.left).div_toward_zero(axis.steps.max(1));
        let mut items = Vec::new();
        for value in axis.labels() {
            let at = axis.along((plot.left, plot.right), value)?;
            items.extend(self.value_label(props, (format, value), color, |room| {
                (room <= spacing).then(|| (at - room.div_toward_zero(2), baseline))
            })?);
        }
        Some(items)
    }
}

/// The most units of a scatter chart's x axis in a frame `width` wide whose labels' zero
/// advances `zero` at their size: as many as the width less [`CHART_SCATTER_FRAME_ROOM`] holds
/// at [`CHART_SCATTER_ZERO_SPACING`] tenths of the zero each, rounded down, at least one and at
/// most [`CHART_AXIS_STEPS`].
pub(super) fn x_units(width: Length, zero: Length) -> i64 {
    x_units_in_span(width - CHART_SCATTER_FRAME_ROOM, zero)
}

/// The most units along a horizontal value axis whose plot span is `span` wide and whose labels'
/// zero advances `zero`: as many as `span` holds at [`CHART_SCATTER_ZERO_SPACING`] tenths of the
/// zero each, rounded down, at least one and at most [`CHART_AXIS_STEPS`].
pub(super) fn x_units_in_span(span: Length, zero: Length) -> i64 {
    let room = i128::from(span.units()) * i128::from(TENTHS);
    let unit = i128::from(zero.units()) * i128::from(CHART_SCATTER_ZERO_SPACING);
    if unit <= 0 {
        return CHART_AXIS_STEPS;
    }
    i64::try_from(room.div_euclid(unit))
        .unwrap_or(CHART_AXIS_STEPS)
        .clamp(1, CHART_AXIS_STEPS)
}

fn apply_scatter_y_crossing(axis: &mut ValueAxis, y_between: bool) {
    if y_between && axis.low.digits.is_negative() {
        let half_neg = Decimal {
            digits: -(TENTHS / 2),
            exponent: -1,
        };
        axis.crossing = half_neg.clamp(axis.low, axis.high);
    }
}

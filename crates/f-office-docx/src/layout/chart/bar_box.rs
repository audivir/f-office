//! Horizontal bars whose plot area the file places by its inner box. The box stands where the file
//! puts it, and the names of the categories break into the room at its left, inside a word where
//! no other place is left. When the value labels do not fit below the box or at its right end,
//! the target places the box again, beside names of one line each.

use f_office_units::{Edges, Length};

use super::bars::{
    HorizontalValueSide, bar_multilevel_left_extra, horizontal_category_max_lines,
    horizontal_category_skip, horizontal_value_side,
};
use super::wrap::WrappedLines;
use super::{BelowLines, ValueAxis, category_props, clamp_span};
use crate::chart::Columns;
use crate::layout::Layout;
use crate::params::{CHART_BAR_BOX_END, CHART_LINES_OUTER_GAP};
use crate::props::RunProps;

/// The names of the categories at the left of horizontal bars: the widest line, and the lines of
/// each name.
pub(super) type SideNames = (Length, Vec<WrappedLines>);

/// The broken names beside a placed box, as their rows hold them.
#[derive(Clone, Copy, Debug)]
struct NameStacks {
    /// The widest line of the names.
    widest: Length,
    /// The lines of the name at the top.
    lines: i64,
    /// The count of the names.
    count: i64,
}

impl NameStacks {
    /// How far the name at the top, in lines of the height `line`, reaches beyond its row with
    /// [`CHART_BAR_BOX_END`] more. The target takes the row's height from the width `across` of
    /// the box, not from its height.
    fn beyond(self, line: Length, across: Length) -> Length {
        let halves = Length::from_units(line.units() * self.lines);
        let row = across.div_toward_zero(self.count);
        let reach = (halves - row).div_toward_zero(2) + CHART_BAR_BOX_END;
        reach.max(Length::ZERO)
    }
}

impl Layout<'_> {
    /// The names of the categories of `chart`, each on one line, or `None` when no category has a
    /// name.
    pub(super) fn one_line_names(&mut self, chart: &Columns) -> Option<SideNames> {
        let widest = self.widest_category(chart)?;
        let props = category_props(chart, chart.label_size);
        let one_line = |name: &String| {
            if name.is_empty() {
                return Some(WrappedLines::default());
            }
            Some(WrappedLines {
                widest: self.chart_text(&props, name)?.width(),
                lines: vec![name.clone()],
                tail: Length::ZERO,
            })
        };
        let names = chart.category_names.as_ref()?;
        let rows = names.iter().map(one_line).collect::<Option<Vec<_>>>()?;
        Some((widest, rows))
    }

    /// The value axis, the box and the names of horizontal bars whose box `plot` leaves no room for the value
    /// labels of `axis`, or `None` when they fit and the box and its broken names stay. The left
    /// edge moves by the width that the breaks saved, from the widest line of the broken
    /// names `broken`, wrapped to `cap`, to the widest name. Then the box moves inside the frame `frame`, up and to the left
    /// with its size as far as the frame allows, and the names start at least
    /// [`CHART_LINES_OUTER_GAP`] from the frame's edge. The top moves up
    /// by what the name at the top reaches less beyond its row on one line in the box with its
    /// labels than broken in the box alone ([`NameStacks::beyond`]). The axis takes the steps that fit in the
    /// length from the start of the names to the end of the last value label, with the room that
    /// the limits keep beyond each.
    pub(super) fn replaced_bar_box(
        &mut self,
        chart: &Columns,
        (axis, props): (&ValueAxis, &RunProps),
        (plot, broken, cap): (Edges<Length>, &[WrappedLines], Option<Length>),
        frame: Edges<Length>,
    ) -> Option<(ValueAxis, Edges<Length>, SideNames)> {
        let (most_right, most_bottom) = self.bar_box_limits(chart, (axis, props), frame)?;
        if plot.right <= most_right && plot.bottom <= most_bottom {
            return None;
        }
        let (widest, rows) = self.one_line_names(chart)?;
        let lines = self.label_lines(chart)?;
        let room = widest + lines.label_gap()? + bar_multilevel_left_extra(chart, lines)?;
        let over = (plot.right - most_right).max(Length::ZERO);
        let stacks = self.name_stacks(chart, (broken, cap), plot)?;
        let moved = plot.left + (widest - stacks.widest).max(Length::ZERO) - over;
        let left = moved.max(frame.left + CHART_LINES_OUTER_GAP + room);
        let (top, bottom) = clamp_span((plot.top, plot.bottom), (frame.top, most_bottom))?;
        let end = frame.right - most_right;
        let start = plot.left - (room - widest) - stacks.widest - CHART_LINES_OUTER_GAP - over;
        let outer = (plot.right + end).min(frame.right) - start.max(frame.left);
        let up = stacks.beyond(lines.line, plot.right - plot.left)
            - NameStacks { lines: 1, ..stacks }.beyond(lines.line, outer);
        let top = (top - up).max(frame.top);
        let right = plot.right - over;
        let placed = Edges {
            left,
            top,
            right,
            bottom,
        };
        if left >= right || top >= bottom {
            return None;
        }
        let span = right + end - (left - room - CHART_LINES_OUTER_GAP);
        let axis = self.bar_axis(chart, props, (Some(span), frame))?;
        Some((axis, placed, (widest, rows)))
    }

    /// The stacks of the broken names `broken`, wrapped to `cap`, at the left of the box `plot`:
    /// each has the lines that its row holds.
    fn name_stacks(
        &mut self,
        chart: &Columns,
        (broken, cap): (&[WrappedLines], Option<Length>),
        plot: Edges<Length>,
    ) -> Option<NameStacks> {
        let line = self.label_lines(chart)?.line;
        let count = i64::try_from(broken.len()).ok()?.max(1);
        let span = plot.bottom - plot.top;
        let skip = horizontal_category_skip(chart, broken, span, line)?;
        let most = horizontal_category_max_lines(span, count, skip, line)?;
        let mut stacks = NameStacks {
            widest: Length::ZERO,
            lines: 1,
            count,
        };
        for name in broken.iter().step_by(skip) {
            let shown = self.truncate_left_category(chart, name, most, cap)?;
            stacks.widest = stacks.widest.max(shown.widest);
            stacks.lines = i64::try_from(shown.lines.len()).ok()?.max(1);
        }
        Some(stacks)
    }

    /// The furthest right and bottom edges of a placed box of horizontal bars in `frame` that
    /// leave room for the value labels of `axis` in the look `props` below it: the frame's edges
    /// for labels that do not stand there.
    fn bar_box_limits(
        &mut self,
        chart: &Columns,
        (axis, props): (&ValueAxis, &RunProps),
        frame: Edges<Length>,
    ) -> Option<(Length, Length)> {
        if chart.axis_forms.value_labels.absent()
            || horizontal_value_side(chart) != HorizontalValueSide::Bottom
        {
            return Some((frame.right, frame.bottom));
        }
        let lines = self.label_lines(chart)?;
        let below = self.side_lines_of(chart, lines, BelowLines::Drawn)?.below;
        let last = if axis.reversed {
            axis.low
        } else {
            axis.label(axis.steps)?
        };
        let format = chart.value_format.as_ref()?.of_end_room();
        let half = (self.written_text(props, (&format, last))?.0)
            .room()
            .div_toward_zero(2);
        Some((
            frame.right - CHART_BAR_BOX_END - half,
            frame.bottom - CHART_LINES_OUTER_GAP - below.band() - below.top_part(),
        ))
    }
}

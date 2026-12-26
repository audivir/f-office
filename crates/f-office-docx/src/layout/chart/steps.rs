//! The steps of a value axis that runs across a chart, a scatter chart's x axis or the value axis
//! of horizontal bars, and the width of its labels. Two limits keep its labels apart: the frame's
//! width limits the count of units before the plot area is known ([`x_units`]), and in the
//! finished plot area a label stands only at each unit that leaves room for it
//! ([`Layout::spaced_steps`]). Both count the whole digits of the values, whatever format the axis
//! writes.

use f_office_units::scale::TENTHS;
use f_office_units::{Edges, Length};

use super::{ValueAxis, decimal_top_power};
use crate::chart::{Columns, Decimal};
use crate::layout::Layout;
use crate::params::{
    CHART_AXIS_STEPS, CHART_SCATTER_FRAME_ROOM, CHART_SCATTER_ZERO_SPACING, CHART_STEP_DIGITS,
};
use crate::props::RunProps;

/// The room that a unit of an axis across the chart needs: [`CHART_SCATTER_ZERO_SPACING`] tenths
/// of the zero for up to [`CHART_STEP_DIGITS`] digits, and the same share of it for each digit
/// more.
#[derive(Clone, Copy, Debug)]
pub(super) struct UnitRoom {
    /// The advance of the zero of the labels' face at their size.
    zero: Length,
    /// The digits before the decimal point of the largest value, at least [`CHART_STEP_DIGITS`].
    digits: i64,
}

impl UnitRoom {
    /// The room for the labels of an axis over `values`, whose zero advances `zero`.
    pub(super) fn of(zero: Length, values: impl IntoIterator<Item = Decimal>) -> Self {
        let digits = (values.into_iter())
            .map(whole_digits)
            .fold(CHART_STEP_DIGITS, i64::max);
        Self { zero, digits }
    }

    /// The room of `units` units.
    fn times(self, units: i64) -> Option<Length> {
        self.zero
            .checked_mul(CHART_SCATTER_ZERO_SPACING * self.digits * units)
            .map(|room| room.div_toward_zero(TENTHS * CHART_STEP_DIGITS))
    }
}

/// The most units of an axis across the bottom of a frame `width` wide: as many as the width less
/// [`CHART_SCATTER_FRAME_ROOM`] holds ([`x_units_in_span`]).
pub(super) fn x_units(width: Length, unit: UnitRoom) -> i64 {
    x_units_in_span(width - CHART_SCATTER_FRAME_ROOM, unit)
}

/// The most units of the room `unit` that `span` holds: at least one and at most
/// [`CHART_AXIS_STEPS`].
pub(super) fn x_units_in_span(span: Length, unit: UnitRoom) -> i64 {
    let holds = |units: &i64| unit.times(*units).is_some_and(|room| room <= span);
    (1..=CHART_AXIS_STEPS).rev().find(holds).unwrap_or(1)
}

impl Layout<'_> {
    /// The most units of the room `unit` for an axis across the bottom of `chart`: over `span`,
    /// the width of a plot area that the file sets, or else in the frame `frame` beside its
    /// legend.
    pub(super) fn most_units(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
        (span, unit): (Option<Length>, UnitRoom),
    ) -> Option<i64> {
        if let Some(span) = span {
            return Some(x_units_in_span(span, unit));
        }
        let width = frame.right - frame.left - self.beside_legend_room(chart, frame)?;
        Some(x_units(width, unit))
    }

    /// The most units of `axis` whose labels stand apart along `span`, in the look `props`: each
    /// takes the room of the whole digits of the widest label, whatever the axis writes, both
    /// lengths in whole dots of the layout device. `None` for an axis without a drawn zero.
    pub(super) fn units_apart(
        &mut self,
        axis: &ValueAxis,
        props: &RunProps,
        span: Length,
    ) -> Option<i64> {
        let zero = self.text_width(props, "0");
        let digits = axis.labels().map(whole_digits).max()?;
        let room = zero.checked_mul(digits)?;
        let run = self.device.snap(span);
        (1..=axis.steps).rev().find(|units| {
            (room.checked_mul(*units)).is_some_and(|room| self.device.floor(room) <= run)
        })
    }

    /// `axis` with its labels and gridlines only at each unit that leaves room for its labels
    /// ([`Self::units_apart`]) in the look `props`, where the axis runs over `span`: at each unit
    /// when the labels fit, else at each second one, third one and so on from the axis' low end.
    /// The ends of the axis stay. An axis whose major unit is `set` and a logarithmic one keep
    /// their labels.
    pub(super) fn spaced_steps(
        &mut self,
        axis: ValueAxis,
        props: &RunProps,
        (span, set): (Length, bool),
    ) -> Option<ValueAxis> {
        if set || axis.log_base.is_some() || axis.steps < 1 {
            return Some(axis);
        }
        let last = axis.along((Length::ZERO, span), axis.label(axis.steps)?)?;
        let first = axis.along((Length::ZERO, span), axis.low)?;
        let run = (last - first).max(first - last);
        let every = (1..axis.steps).find(|every| {
            (run.checked_mul(*every))
                .and_then(|run| self.units_apart(&axis, props, run))
                .is_some_and(|units| units == axis.steps)
        });
        axis.at_each(every.unwrap_or(axis.steps))
    }
}

/// The digits of `value` before its decimal point, at least one.
fn whole_digits(value: Decimal) -> i64 {
    if value.digits == 0 {
        return 1;
    }
    (i64::from(decimal_top_power(value)) + 1).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(count: i64) -> Length {
        Length::from_half_points(2 * count).unwrap()
    }

    const fn whole(digits: i64) -> Decimal {
        Decimal {
            digits,
            exponent: 0,
        }
    }

    #[test]
    fn takes_as_many_units_as_the_frame_holds_at_the_digits_of_the_largest_value() {
        // Zeros of 5 pt need 37.5 pt for a unit, and 50 pt with eight digits: a frame of 172 pt
        // less 22 pt holds exactly 4 and 3. At least one unit, at most ten, and ten for a zero
        // without an advance.
        let cases = [
            (172, 5, 0, 4),
            (172, 5, 999_999, 4),
            (171, 5, 9, 3),
            (172, 5, -12_000_000, 3),
            (171, 5, 12_000_000, 2),
            (10, 5, 9, 1),
            (1_000, 5, 9, 10),
            (172, 0, 9, 10),
        ];
        let units = cases.map(|(width, zero, value, _)| {
            x_units(points(width), UnitRoom::of(points(zero), [whole(value)]))
        });
        assert_eq!(units, cases.map(|(.., units)| units));
    }
}

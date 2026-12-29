//! Charts in their frames: the plot area, the bars and the axis labels of a clustered column
//! chart, and of the charts that F-Office draws from its rules: line charts, scatter charts and
//! charts of horizontal bars.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::effect::OuterShadow;
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::shape::{CompoundLine, ShapeLook};
use f_office_drawingml::theme::ShapeTheme;
use f_office_fonts::FontId;
use f_office_paint::{
    FillRule, Glyph, GlyphRun, Group, GroupClip, Item, Opacity, PathCommand, PathItem, Point, Rect,
    Rgb, stroke,
};
use f_office_units::scale::{PERCENT, TENTHS, THOUSANDTHS};
use f_office_units::{Edges, Length};
use std::borrow::Cow;

use super::decisions::{self, ChartUnits, SolidPaint};
use super::floating::compound_parts;
use super::{Layout, shadow};
use crate::chart::{
    AxisForms, AxisTitles, BarPointFill, BarStacking, CategoryCrossing, ChartGroup, Columns,
    DataLabelBox, Decimal, LabelFormat, LabelPiece, LayoutBox, LayoutCorner, LayoutMode,
    LegendPlace, LineDash, LineExtras, LineLook, Marker, MarkerSymbol, PlotLayout, PlotPlace,
    PlotRule, SecondaryValueAxis, SeriesFill, SeriesLabels, SetScale, StyleWidth, TickMark,
    ValueLabels, WrittenLabel,
};
use crate::grid::{Device, Rounding, TextObject};
use crate::params::{
    CHART_AXIS_HEADROOM, CHART_AXIS_LABEL_ROOM, CHART_AXIS_NONZERO_RATIO, CHART_AXIS_SPARE_LINES,
    CHART_AXIS_STEP_LIMIT, CHART_AXIS_STEP_TOLERANCE, CHART_AXIS_STEPS, CHART_AXIS_UNITS,
    CHART_BOTTOM, CHART_BOTTOM_PER_SIZE, CHART_DATA_TABLE_BOTTOM, CHART_DATA_TABLE_LEFT,
    CHART_DATA_TABLE_MANUAL_LEFT, CHART_LABEL_OFFSET_LEAST, CHART_LABEL_OFFSET_PARTS,
    CHART_LINES_BAND_ASCENT_PARTS, CHART_LINES_BOTTOM, CHART_LINES_CATEGORY_TOP_PARTS,
    CHART_LINES_LABEL_GAP_LINE, CHART_LINES_LABEL_START, CHART_LINES_LEGEND_PAD,
    CHART_LINES_LEGEND_ROOM, CHART_LINES_OUTER_GAP, CHART_LINES_TITLE_LABEL_TOP,
    CHART_LINES_UNTITLED_LABEL_TOP, CHART_LINES_UNTITLED_TOP, CHART_LINES_VALUE_BASELINE_DESCENTS,
    CHART_LINES_VALUE_BASELINE_PARTS, CHART_MINOR_GRID_SUBDIVISIONS, CHART_PLOT_RIGHT,
    CHART_ROOM_END_LABELS, CHART_SCATTER_CROSS_BETWEEN_TENTHS, CHART_SIDE_LEGEND_BESIDE,
    CHART_SIDE_LEGEND_WIDEST, CHART_STYLE_LINE_STYLES, CHART_STYLE_MARKER_BASE,
    CHART_STYLE_MARKER_LINES, CHART_TITLE_LABEL_TOP, CHART_TITLE_TOP, CHART_TURNED_LABEL_LEFT,
    CHART_UP_DOWN_ZERO_HEIGHT, CHART_VALUE_LABEL_GAP, CHART_VALUE_LABEL_LEFT,
    MAX_CHART_LINE_DASHES, MAX_CHART_MINOR_GRIDLINES,
};
use crate::props::RunProps;
use crate::quirks::Quirks;
use crate::styles::Theme;

/// The automatic scale of a value axis that starts at zero: its major unit and the number of
/// units up to its top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scale {
    /// The major unit, the distance between two gridlines.
    pub(super) unit: Decimal,
    /// The number of units from zero to the axis' top.
    pub(super) steps: i64,
}

impl Scale {
    /// The scale for values whose largest is `max`, above zero: the smallest major unit of
    /// [`CHART_AXIS_UNITS`] times a power of ten for which the largest value times the
    /// headroom takes at most [`CHART_AXIS_STEPS`] units, and the units that it takes,
    /// rounded up.
    pub(super) fn of(max: Decimal) -> Option<Self> {
        if !max.is_positive() {
            return None;
        }
        // The largest value with the headroom, in thousandths: `need` × 10^`exponent`.
        let need = i128::from(max.digits) * i128::from(CHART_AXIS_HEADROOM);
        let exponent = max.exponent;
        // The unit must reach a tenth of `need` at most steps; start a few powers below it.
        let magnitude = i32::try_from(need.unsigned_abs().checked_ilog10()?).ok()?;
        let first = exponent
            .checked_add(magnitude)?
            .checked_sub(i32::try_from(THOUSANDTHS.ilog10()).ok()?)?
            .checked_sub(TEN_POWERS)?;
        (first..first.checked_add(TEN_POWERS * 2)?).find_map(|power| {
            CHART_AXIS_UNITS.into_iter().find_map(|multiple| {
                let unit = Decimal {
                    digits: multiple,
                    exponent: power,
                };
                let steps = steps_for(need, exponent, unit)?;
                (steps <= CHART_AXIS_STEPS).then_some(Self {
                    unit: unit.normalized(),
                    steps,
                })
            })
        })
    }

    /// The axis' top value.
    pub(super) fn top(self) -> Decimal {
        Decimal {
            digits: self.unit.digits * self.steps,
            exponent: self.unit.exponent,
        }
        .normalized()
    }
}

/// How many powers of ten [`Scale::of`] tries on each side of the largest value's.
const TEN_POWERS: i32 = 2;

/// The units of `unit` that `need` thousandths × 10^`exponent` takes, rounded up.
fn steps_for(need: i128, exponent: i32, unit: Decimal) -> Option<i64> {
    let low = exponent.min(unit.exponent);
    let numerator = need.checked_mul(ten_power(exponent, low)?)?;
    let denominator = i128::from(unit.digits)
        .checked_mul(i128::from(THOUSANDTHS))?
        .checked_mul(ten_power(unit.exponent, low)?)?;
    i64::try_from(numerator.checked_add(denominator - 1)? / denominator).ok()
}

/// Significant digits retained when aligning chart decimals of widely separated exponents into
/// `i128` (`18`, matching `i64::MAX.ilog10()`, exceeding IEEE-754 `f64` precision while leaving
/// ample `i128` headroom for axis bounds, headroom, and length products).
pub(super) const DECIMAL_SCALE_PRECISION: i32 = i64::MAX.ilog10().cast_signed();

/// Order of magnitude (`floor(log10(|value|))`) of a non-zero [`Decimal`].
pub(super) fn decimal_top_power(value: Decimal) -> i32 {
    let digits = i32::try_from(value.digits.unsigned_abs().ilog10()).unwrap_or(0);
    value.exponent.saturating_add(digits)
}

/// Scales `value` to `10^low` units, preserving its sign and truncating digits below `10^low`.
pub(super) fn scale_decimal_to(value: Decimal, low: i32) -> Option<i128> {
    if value.digits == 0 {
        return Some(0);
    }
    if value.exponent >= low {
        return i128::from(value.digits).checked_mul(ten_power(value.exponent, low)?);
    }
    let Some(divisor) = ten_power(low, value.exponent) else {
        return Some(0);
    };
    Some(i128::from(value.digits) / divisor)
}

/// 10^(`exponent` − `low`): the factor that brings a decimal of `exponent` to the lower
/// exponent `low` of two, so that both count in the same unit. `None` when `exponent` lies
/// below `low` or the power leaves an `i128`.
fn ten_power(exponent: i32, low: i32) -> Option<i128> {
    i128::from(TENTHS).checked_pow(u32::try_from(exponent - low).ok()?)
}

/// The value axis of a drawn chart: its lowest and highest values, its major unit, the number
/// of units from its lowest value that its labels and gridlines take, and the value at which
/// the category axis crosses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ValueAxis {
    /// The lowest value, at the plot area's bottom (or top when `reversed`).
    pub(super) low: Decimal,
    /// The highest value, at the plot area's top (or bottom when `reversed`).
    pub(super) high: Decimal,
    /// The major unit, the distance between two gridlines (or `log_base` for a log axis).
    pub(super) unit: Decimal,
    /// The number of units from the lowest value to the last label, at or below the highest.
    pub(super) steps: i64,
    /// The value at which the category axis crosses.
    pub(super) crossing: Decimal,
    /// The logarithmic base (`c:scaling/c:logBase`), or `None` for a linear axis.
    pub(super) log_base: Option<Decimal>,
    /// Whether values run in reverse (`c:scaling/c:orientation val="maxMin"`).
    pub(super) reversed: bool,
}

/// How far `c:crossBetween val="between"` shifts an axis of a scatter or bubble chart along the
/// axis that it crosses.
const HALF_UNIT_BELOW: Decimal = Decimal {
    digits: CHART_SCATTER_CROSS_BETWEEN_TENTHS,
    exponent: -1,
};

/// The digits that [`ValueAxis::of`] adds below the lowest power of ten of the chart's numbers:
/// those of a thousandth, the unit of [`CHART_AXIS_HEADROOM`], so that the headroom counts in
/// whole units.
const HEADROOM_PLACES: u32 = THOUSANDTHS.ilog10();

impl ValueAxis {
    /// The automatic axis of Word's default chart: from zero to the top of [`Scale::of`] for
    /// the largest value, crossed at zero.
    pub(super) fn from_zero(chart: &Columns) -> Option<Self> {
        let scale = Scale::of(values(chart).max()?)?;
        Some(Self {
            low: ZERO,
            high: scale.top(),
            unit: scale.unit,
            steps: scale.steps,
            crossing: ZERO,
            log_base: None,
            reversed: false,
        })
    }

    /// The axis of `chart` from the values and what the axis sets: the
    /// highest value is the largest value with the headroom of [`CHART_AXIS_HEADROOM`] over
    /// its distance from the smallest value or zero, and zero when no value is above zero; the
    /// lowest is zero when no value is below zero, else the smallest value less the same
    /// headroom over its distance from the largest value or zero. The major unit is the
    /// smallest of [`CHART_AXIS_UNITS`] times a power of ten at which the axis, rounded out to
    /// whole units, takes at most [`CHART_AXIS_STEPS`] units. A set minimum, maximum or major
    /// unit (`c:min`, `c:max` and `c:majorUnit` of the value axis) takes the place of the
    /// automatic one, and a set minimum is the start of the units. The category axis crosses
    /// at zero, or at the end of the axis nearer to zero when zero is not on it
    /// (`c:crosses val="autoZero"`). `None` when a number leaves an `i128`, when the highest value
    /// does not lie above the lowest, or when the units are more than
    /// [`CHART_AXIS_STEP_LIMIT`].
    pub(super) fn of(chart: &Columns) -> Option<Self> {
        Self::with_most(chart, CHART_AXIS_STEPS)
    }

    /// The axis of [`Self::of`] whose automatic major unit takes at most `most` units in
    /// place of [`CHART_AXIS_STEPS`].
    fn with_most(chart: &Columns, most: i64) -> Option<Self> {
        Self::for_chart(chart, most)
    }

    /// The value axis of `chart` whose automatic major unit takes at most `most` units: for
    /// stacked and 100%-stacked bars or lines, over their cumulative category totals (with
    /// automatic ends capped at `[-1, 1]` for 100%-stacked charts); for other charts, over their
    /// series values.
    pub(super) fn for_chart(chart: &Columns, most: i64) -> Option<Self> {
        let mut axis = Self::unadjusted_for_chart(chart, most)?;
        axis.cross(
            chart.category_crossing.unwrap_or_default(),
            chart.scatter_cross_between.x_between,
        );
        Some(axis)
    }

    /// Computes the value axis bounds of `chart` before applying `chart.category_crossing`.
    fn unadjusted_for_chart(chart: &Columns, most: i64) -> Option<Self> {
        let is_stacked = |s: Option<BarStacking>| {
            matches!(s, Some(BarStacking::Stacked | BarStacking::PercentStacked))
        };
        let stacked_bars = is_stacked(chart.group.stacking());
        if chart.secondary_axis.is_some() {
            if let ChartGroup::Lines {
                stacking,
                secondary: Some((start, _)),
                ..
            } = chart.group
            {
                let stacked = is_stacked(Some(stacking));
                let clamp_unit = stacking == BarStacking::PercentStacked;
                let vals = line_slice_axis_values(
                    chart.series.get(..start).unwrap_or_default(),
                    chart.series_error_bars.get(..start).unwrap_or(&[]),
                    stacking,
                    chart.categories,
                )?;
                return Self::over_with(
                    vals.into_iter(),
                    chart.scale,
                    most,
                    (clamp_unit, !stacked),
                );
            }
            return Self::over_combo_group(
                chart,
                !chart.group.bars_on_secondary(),
                (chart.scale, most),
            );
        }
        let stacked_lines = is_stacked(chart.group.line_stacking());
        if !stacked_bars && !stacked_lines {
            return Self::unstacked_for_chart(chart, most);
        }
        let clamp_unit = [chart.group.stacking(), chart.group.line_stacking()]
            .contains(&Some(BarStacking::PercentStacked));
        let mut combined = axis_bar_values(chart, stacked_bars)?;
        combined.extend(axis_line_values(chart, stacked_lines)?);
        Self::over_with(combined.into_iter(), chart.scale, most, (clamp_unit, false))
    }

    /// The value axis over one group of the combination chart `chart`, its columns when `bars` is
    /// set and its second group otherwise, with the set scale `scale` and at most `most` units.
    fn over_combo_group(
        chart: &Columns,
        bars: bool,
        (scale, most): (SetScale, i64),
    ) -> Option<Self> {
        let stacking = if bars {
            chart.group.stacking()
        } else {
            chart.group.secondary_line_stacking()
        };
        let clamp_unit = stacking == Some(BarStacking::PercentStacked);
        let stacked = clamp_unit || stacking == Some(BarStacking::Stacked);
        let vals = if bars {
            axis_bar_values(chart, stacked)?
        } else {
            axis_line_values(chart, stacked)?
        };
        Self::over_with(vals.into_iter(), scale, most, (clamp_unit, !stacked))
    }

    fn unstacked_for_chart(chart: &Columns, most: i64) -> Option<Self> {
        let mut all: Vec<Decimal> = values(chart).collect();
        all.extend(error_bars::error_bar_axis_values(
            &chart.series,
            &chart.series_error_bars,
        ));
        let scatter_xs = match &chart.group {
            ChartGroup::Scatter { x_values, .. } => Some(x_values.as_slice()),
            ChartGroup::Bubble(b) => Some(b.x_values.as_slice()),
            _ => None,
        };
        all.extend(trendlines::trendline_axis_values(
            &chart.series,
            scatter_xs,
            chart.backward_categories,
            &chart.series_trendlines,
        ));
        match &chart.group {
            ChartGroup::Bubble(b) => {
                Self::over_bubble(all.into_iter(), chart.scale, most, b.bubble_scale)
            }
            ChartGroup::Radar(_) => Self::over_radar(all.into_iter(), chart.scale, most),
            _ => Self::over(all.into_iter(), chart.scale, most),
        }
    }

    /// Lets the other axis cross at `crossing`, and an automatic crossing shift by `between`
    /// ([`Self::apply_cross_between`]). A crossing at a set value shifts as far.
    pub(super) fn cross(&mut self, crossing: CategoryCrossing, between: bool) {
        match crossing {
            CategoryCrossing::AutoZero => self.apply_cross_between(between),
            CategoryCrossing::Min => self.crossing = self.low,
            CategoryCrossing::Max => self.crossing = self.high,
            CategoryCrossing::At(value) => {
                let place = if between && self.log_base.is_none() {
                    sum(value, HALF_UNIT_BELOW).unwrap_or(value)
                } else {
                    value
                };
                self.crossing = place.clamp(self.low, self.high);
            }
        }
    }

    /// Shifts the axis crossing to `clamp(-0.5, low, high)` when `between` is set on a linear
    /// scatter or bubble axis whose minimum is negative.
    fn apply_cross_between(&mut self, between: bool) {
        if self.log_base.is_none() && between && self.low.digits.is_negative() {
            self.crossing = HALF_UNIT_BELOW.clamp(self.low, self.high);
        }
    }

    /// Computes the secondary right value axis over the series of `chart` that stand on it.
    fn for_secondary(chart: &Columns, sec: &SecondaryValueAxis, most: i64) -> Option<Self> {
        if let ChartGroup::Lines {
            secondary: Some((start, stacking)),
            ..
        } = chart.group
        {
            let stacked = matches!(stacking, BarStacking::Stacked | BarStacking::PercentStacked);
            let clamp_unit = stacking == BarStacking::PercentStacked;
            let vals = line_slice_axis_values(
                chart.series.get(start..).unwrap_or_default(),
                chart.series_error_bars.get(start..).unwrap_or(&[]),
                stacking,
                chart.categories,
            )?;
            return Self::over_with(vals.into_iter(), sec.scale, most, (clamp_unit, !stacked));
        }
        let mut axis =
            Self::over_combo_group(chart, chart.group.bars_on_secondary(), (sec.scale, most))?;
        axis.cross(sec.category_crossing, false);
        Some(axis)
    }

    /// The axis of [`Self::with_most`] over `values`, with what the axis sets `set`.
    pub(super) fn over(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        most: i64,
    ) -> Option<Self> {
        Self::over_with(values, set, most, (false, true))
    }

    /// The value axis of a bubble chart whose values are padded outward by half the bubble
    /// diameter share (`(3 / 20) * (bubble_scale / 100) * (max(0, max) - min(0, min))`) without
    /// extra percentage headroom, choosing the smallest unit whose needed span fits in `most`.
    pub(super) fn over_bubble(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        most: i64,
        bubble_scale: u32,
    ) -> Option<Self> {
        if let Some(base) = set.log_base {
            return Self::of_log(values, set, base);
        }
        let padded = bubble::bubble_padded_bounds(values.clone(), bubble_scale);
        let needs = match padded {
            Some(bounds) => AxisNeeds::of(bounds.into_iter(), set, (false, false, false))?,
            None => AxisNeeds::of(values, set, (false, false, false))?,
        };
        Self::of_needs(&needs, most, set.reversed)
    }

    /// The axis of [`Self::over`], clamping automatic headroom to `[-1, 1]` when `clamp_unit`
    /// is set (100%-stacked charts), and allowing a non-zero automatic inner bound when
    /// `allow_nonzero` is set (unstacked charts).
    /// Radar value axis: snaps automatic bounds without extra headroom (`headroom = false`).
    fn over_radar(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        most: i64,
    ) -> Option<Self> {
        if let Some(base) = set.log_base {
            return Self::of_log(values, set, base);
        }
        let needs = AxisNeeds::of(values, set, (false, false, false))?;
        Self::of_needs(&needs, most, set.reversed)
    }

    fn over_with(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        most: i64,
        (clamp_unit, allow_nonzero): (bool, bool),
    ) -> Option<Self> {
        if let Some(base) = set.log_base {
            return Self::of_log(values, set, base);
        }
        let needs = AxisNeeds::of(values, set, (clamp_unit, true, allow_nonzero))?;
        Self::of_needs(&needs, most, set.reversed)
    }

    /// Logarithmic value axis with base `base`: automatic bounds snap outward to exact integer
    /// powers of `base` (without extra headroom), major labels step by powers of `base`, and
    /// `autoZero` crosses at `1` (`base^0`) clamped to `[low, high]`.
    fn of_log(values: impl Iterator<Item = Decimal>, set: SetScale, base: Decimal) -> Option<Self> {
        let (low, high) = log_axis_bounds(values, set, base)?;
        let steps = log_step_count(low, high, base);
        Some(Self {
            low,
            high,
            unit: base,
            steps,
            crossing: ONE.clamp(low, high),
            log_base: Some(base),
            reversed: set.reversed,
        })
    }

    /// The axis of `chart`'s series values whose automatic major unit takes at most `most`
    /// units, without headroom: its highest value is the largest value, or zero when no value
    /// lies above zero, and its lowest the smallest value, or zero when no value lies below
    /// zero, each rounded out to whole units; a 3-D column chart's axis
    /// (`ChartColumns3D::Picture`). `None` as [`Self::over`] gives it.
    pub(super) fn flush_for_chart(chart: &Columns, most: i64) -> Option<Self> {
        let stacked = matches!(
            chart.group.stacking(),
            Some(BarStacking::Stacked | BarStacking::PercentStacked)
        );
        let vals = axis_bar_values(chart, stacked)?;
        let needs = AxisNeeds::of(vals.into_iter(), chart.scale, (false, false, false))?;
        Self::of_needs(&needs, most, chart.scale.reversed)
    }

    /// The axis that `needs` ask for, choosing the smallest automatic major unit whose needed
    /// span fits in `most` units (allowing outward snapping of two non-zero automatic ends to
    /// yield `most + 1` intervals).
    fn of_needs(needs: &AxisNeeds, most: i64, reversed: bool) -> Option<Self> {
        let (unit, (low, high, units)) = needs.unit_and_ends(most)?;
        if units > i128::from(CHART_AXIS_STEP_LIMIT) {
            return None;
        }
        Some(Self {
            low: needs.decimal(low)?,
            high: needs.decimal(high)?,
            unit: needs.decimal(unit)?,
            steps: axis_step_count(high.checked_sub(low)?, unit, needs.exponent)?,
            crossing: needs.decimal(0_i128.clamp(low, high))?,
            log_base: None,
            reversed,
        })
    }

    /// Whether `self.crossing` sits at the visual start edge (bottom for vertical, left for
    /// horizontal).
    pub(super) fn crossing_at_start(&self) -> bool {
        if self.reversed {
            self.crossing == self.high
        } else {
            self.crossing == self.low
        }
    }

    /// Whether `self.crossing` sits at the visual end edge (top for vertical, right for
    /// horizontal).
    pub(super) fn crossing_at_end(&self) -> bool {
        if self.reversed {
            self.crossing == self.low
        } else {
            self.crossing == self.high
        }
    }

    /// The value of the label `step` units above the lowest value.
    pub(super) fn label(&self, step: i64) -> Option<Decimal> {
        if let Some(base) = self.log_base {
            let exp = i32::try_from(step).ok()?;
            return mul_decimal(self.low, log_power_decimal(base, exp)?);
        }
        let rise = Decimal {
            digits: self.unit.digits.checked_mul(step)?,
            exponent: self.unit.exponent,
        };
        let value = sum(self.low, rise)?;
        if value != ZERO && within_step_tolerance(value, self.unit) {
            Some(ZERO)
        } else {
            Some(value)
        }
    }

    /// The axis with a label and a gridline at each `every`th of its units from the lowest value.
    fn at_each(self, every: i64) -> Option<Self> {
        let unit = Decimal {
            digits: self.unit.digits.checked_mul(every)?,
            ..self.unit
        };
        let steps = self.steps.checked_div(every)?;
        Some(Self {
            unit,
            steps,
            ..self
        })
    }

    /// The labels' values, from the lowest.
    pub(super) fn labels(&self) -> impl Iterator<Item = Decimal> + '_ {
        (0..=self.steps).map_while(|step| self.label(step))
    }

    /// Minor step values from `self.low` to `self.high` inclusive at step `explicit_minor` (or
    /// `self.unit / CHART_MINOR_GRID_SUBDIVISIONS` when omitted), including `self.low`,
    /// `self.high`, `self.crossing`, and major positions.
    pub(super) fn minor_steps(&self, explicit_minor: Option<Decimal>) -> Vec<Decimal> {
        if let Some(base) = self.log_base {
            return self.log_minor_steps(base);
        }
        let minor_unit = match explicit_minor {
            Some(unit) if unit.is_positive() => unit,
            _ => {
                let five = Decimal {
                    digits: CHART_MINOR_GRID_SUBDIVISIONS,
                    exponent: 0,
                };
                let Some(unit) = self.unit.divided_by(five) else {
                    return Vec::new();
                };
                unit
            }
        };
        let mut out = Vec::new();
        for step in 0..=MAX_CHART_MINOR_GRIDLINES {
            let Some(digits) = minor_unit.digits.checked_mul(step) else {
                break;
            };
            let rise = Decimal {
                digits,
                exponent: minor_unit.exponent,
            };
            let Some(value) = sum(self.low, rise) else {
                break;
            };
            if value > self.high {
                break;
            }
            out.push(value);
        }
        out
    }

    /// Logarithmic minor steps `m * base^k` for integer `2 <= m < ceil(base)` inside `(low, high)`.
    fn log_minor_steps(&self, base: Decimal) -> Vec<Decimal> {
        let Some(ceil_base) = decimal_ceil_int(base) else {
            return Vec::new();
        };
        let limit = usize::try_from(MAX_CHART_MINOR_GRIDLINES).unwrap_or(usize::MAX);
        let mut out = Vec::new();
        for step in 0..=self.steps {
            let Some(decade) = self.label(step) else {
                break;
            };
            for mult in 2..ceil_base {
                let Some(val) = mul_decimal(
                    decade,
                    Decimal {
                        digits: mult,
                        exponent: 0,
                    },
                ) else {
                    break;
                };
                if val >= self.high {
                    break;
                }
                if val > self.low {
                    out.push(val);
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// Minor gridline values strictly between `self.low` and `self.high` at step `explicit_minor`
    /// (or `self.unit / CHART_MINOR_GRID_SUBDIVISIONS` when omitted), omitting values that
    /// coincide with any major gridline or `self.crossing`.
    pub(super) fn minor_labels(&self, explicit_minor: Option<Decimal>) -> Vec<Decimal> {
        let majors: Vec<Decimal> = self.labels().collect();
        self.minor_steps(explicit_minor)
            .into_iter()
            .filter(|&value| {
                value > self.low
                    && value < self.high
                    && value != self.crossing
                    && !majors.contains(&value)
            })
            .collect()
    }

    /// Where `value` lies on the axis drawn from `from`, the place of its lowest value, to
    /// `to`, the place of its highest, such as from a plot area's bottom up to its top: its
    /// share of the axis from `from`, rounded toward `from`, for a value on the axis or beyond
    /// it at its nearer end.
    pub(super) fn along(&self, (from, to): (Length, Length), value: Decimal) -> Option<Length> {
        self.along_unclamped((from, to), value.clamp(self.low, self.high))
    }

    /// Where `value` lies linearly (or logarithmically when `self.log_base` is set) along
    /// `(from, to)` without clamping to `[self.low, self.high]`, flipping endpoints when
    /// `self.reversed` is set.
    pub(super) fn along_unclamped(
        &self,
        (from, to): (Length, Length),
        value: Decimal,
    ) -> Option<Length> {
        let ends = if self.reversed {
            (to, from)
        } else {
            (from, to)
        };
        if self.log_base.is_some() {
            return log_along_unclamped(ends, (self.low, self.high), value);
        }
        let span = sum(self.high, negated(self.low)?)?;
        Some(ends.0 + share(ends.1 - ends.0, sum(value, negated(self.low)?)?, span)?)
    }
}

/// Minimum and maximum strictly positive values in `values`, or `None` when none exist.
fn positive_range(values: impl Iterator<Item = Decimal>) -> Option<(Decimal, Decimal)> {
    values
        .filter(|v| v.is_positive())
        .fold(None, |acc, v| match acc {
            Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
            None => Some((v, v)),
        })
}

/// Resolves one logarithmic axis end bound (`low` when `clamp_unit` is true, else `high`).
fn log_end_bound(
    explicit: Option<Decimal>,
    data_bound: Option<Decimal>,
    base: Decimal,
    is_low: bool,
) -> Option<Decimal> {
    if let Some(bound) = explicit {
        return bound.is_positive().then_some(bound);
    }
    let (lo_exp, hi_exp) = log_bounds_exp(data_bound?, base)?;
    let exp = if is_low { lo_exp.min(0) } else { hi_exp };
    log_power_decimal(base, exp)
}

/// Resolves `(low, high)` bounds of a logarithmic value axis with base `base`.
fn log_axis_bounds(
    values: impl Iterator<Item = Decimal>,
    set: SetScale,
    base: Decimal,
) -> Option<(Decimal, Decimal)> {
    let range = positive_range(values);
    let low = log_end_bound(set.min, range.map(|r| r.0), base, true)?;
    let mut high = log_end_bound(set.max, range.map(|r| r.1), base, false)?;
    if high <= low {
        high = set.max.is_none().then(|| mul_decimal(low, base))??;
    }
    Some((low, high))
}

/// Counts multiplicative `base` steps from `low` up to `high`, capped at `CHART_AXIS_STEP_LIMIT`.
fn log_step_count(low: Decimal, high: Decimal, base: Decimal) -> i64 {
    let mut steps = 0_i64;
    let mut current = low;
    while steps < CHART_AXIS_STEP_LIMIT {
        let Some(next) = mul_decimal(current, base).filter(|&v| v <= high) else {
            break;
        };
        current = next;
        steps += 1;
    }
    steps
}

/// Maps `value` logarithmically along `(from, to)` for bounds `(low, high)` using 128-bit `Fixed`.
fn log_along_unclamped(
    (from, to): (Length, Length),
    (low, high): (Decimal, Decimal),
    value: Decimal,
) -> Option<Length> {
    let ln_low = trendline_math::Fixed::from_decimal(low)?.ln()?;
    let ln_high = trendline_math::Fixed::from_decimal(high)?.ln()?;
    let ln_val = trendline_math::Fixed::from_decimal(value)?.ln()?;
    let span = ln_high.sub(ln_low)?.raw();
    if span <= 0 {
        return None;
    }
    let num = ln_val.sub(ln_low)?.raw();
    let dist = i128::from((to - from).units());
    let offset = i64::try_from(dist.checked_mul(num)? / span).ok()?;
    Some(from + Length::from_units(offset))
}

/// Multiplies two [`Decimal`] values in `i128` precision and normalizes trailing zeros.
fn mul_decimal(a: Decimal, b: Decimal) -> Option<Decimal> {
    let mut digits = i128::from(a.digits).checked_mul(i128::from(b.digits))?;
    let mut exponent = a.exponent.checked_add(b.exponent)?;
    if digits == 0 {
        return Some(ZERO);
    }
    let ten = i128::from(TENTHS);
    while digits % ten == 0 {
        digits /= ten;
        exponent = exponent.checked_add(1)?;
    }
    Some(Decimal {
        digits: i64::try_from(digits).ok()?,
        exponent,
    })
}

/// Ceiling integer `ceil(value)` for positive `value`.
fn decimal_ceil_int(value: Decimal) -> Option<i64> {
    if !value.is_positive() {
        return None;
    }
    let digits = i128::from(value.digits);
    let ten = i128::from(TENTHS);
    let whole = if value.exponent >= 0 {
        digits.checked_mul(ten.checked_pow(u32::try_from(value.exponent).ok()?)?)?
    } else {
        let pow = ten.checked_pow(u32::try_from(-value.exponent).ok()?)?;
        digits.checked_add(pow - 1)? / pow
    };
    i64::try_from(whole).ok()
}

/// Exact power `base^exp` in [`Decimal`], using exact multiplication/division where possible and
/// falling back to 128-bit fixed-point `exp(exp * ln(base))` for non-terminating negative powers.
fn log_power_decimal(base: Decimal, exp: i32) -> Option<Decimal> {
    if exp.abs() > crate::params::CHART_LOG_AXIS_MAX_EXP {
        return None;
    }
    if exp == 0 {
        return Some(ONE);
    }
    let mut acc = ONE;
    if exp > 0 {
        for _ in 0..exp {
            acc = mul_decimal(acc, base)?;
        }
        return Some(acc);
    }
    let mut exact = Some(ONE);
    for _ in 0..(-exp) {
        exact = exact.and_then(|v| v.divided_by(base));
    }
    if let Some(value) = exact {
        return Some(value.normalized());
    }
    let ln_base = trendline_math::Fixed::from_decimal(base)?.ln()?;
    ln_base
        .mul(trendline_math::Fixed::from_i64(i64::from(exp))?)?
        .exp()?
        .to_decimal()
}

/// Exact integer bounds `(floor(log_base(val)), ceil(log_base(val)))` for `val > 0, base >= 2`.
fn log_bounds_exp(val: Decimal, base: Decimal) -> Option<(i32, i32)> {
    let max_exp = crate::params::CHART_LOG_AXIS_MAX_EXP;
    if !val.is_positive() {
        return None;
    }
    if val >= ONE {
        let mut k = 0_i32;
        let mut pow = ONE;
        while pow < val && k < max_exp {
            k += 1;
            pow = log_power_decimal(base, k)?;
        }
        if pow == val {
            Some((k, k))
        } else {
            Some((k - 1, k))
        }
    } else {
        let mut k = 0_i32;
        let mut pow = ONE;
        while pow > val && k > -max_exp {
            k -= 1;
            pow = log_power_decimal(base, k)?;
        }
        if pow == val {
            Some((k, k))
        } else {
            Some((k, k + 1))
        }
    }
}

/// What stands across the bottom of a drawn chart's plot area.
#[derive(Clone, Copy)]
pub(super) enum Across<'a> {
    /// The categories, each a band of the plot area's width.
    Bands,
    /// The x axis of a scatter chart, and the x values of each series.
    Values(ValueAxis, &'a [Vec<Option<Decimal>>]),
}

impl Across<'_> {
    /// Whether the point `point` of the series `index` has no x value, so that it shows nothing.
    fn lacks_x(&self, index: usize, point: i64) -> bool {
        let Self::Values(_, x_values) = self else {
            return false;
        };
        let x = (x_values.get(index)).and_then(|xs| xs.get(usize::try_from(point).ok()?));
        matches!(x, Some(None))
    }
}

/// Where a vertical 2-D chart's primary value labels stand relative to the plot area.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ValueLabelSide {
    /// Outside left of `plot.left` (right-aligned).
    LeftEdge,
    /// Outside right of `plot.right` (left-aligned).
    RightEdge,
    /// Beside a shifted interior value axis line inside `plot`.
    Interior,
}

/// Resolves which side of `plot` holds a vertical 2-D chart's primary value labels.
pub(super) const fn vertical_value_label_side(chart: &Columns) -> ValueLabelSide {
    use crate::chart::{ValueCrossing, ValueLabels};
    match chart.axis_forms.value_labels {
        ValueLabels::Low => ValueLabelSide::LeftEdge,
        ValueLabels::High => ValueLabelSide::RightEdge,
        ValueLabels::Shown | ValueLabels::Hidden | ValueLabels::Deleted => {
            let reversed = primary_value_at_right(chart);
            match chart.value_crossing {
                ValueCrossing::Start => {
                    if reversed {
                        ValueLabelSide::RightEdge
                    } else {
                        ValueLabelSide::LeftEdge
                    }
                }
                ValueCrossing::Max => {
                    if reversed {
                        ValueLabelSide::LeftEdge
                    } else {
                        ValueLabelSide::RightEdge
                    }
                }
                ValueCrossing::At(_) => ValueLabelSide::Interior,
            }
        }
    }
}

/// Whether the category labels of `chart`, when its category axis crosses inside the plot area,
/// hang from that axis: those of a flat chart of vertical values with an automatic plot area.
fn hangs_inside(chart: &Columns) -> bool {
    chart.plot_place == PlotPlace::Automatic && hangs_in_flat_chart(chart)
}

/// Whether `chart` is flat, with vertical values and category labels that no data table holds.
fn hangs_in_flat_chart(chart: &Columns) -> bool {
    !chart.axis_forms.category_hidden
        && chart.category_names.is_some()
        && chart.data_table.is_none()
        && !chart.group.is_3d()
        && !chart.group.is_xy_values()
        && !chart.group.is_horizontal_bars()
}

/// Whether a title of the axis across the bottom stands below the plot area of `chart`, a flat one
/// of vertical values with an automatic plot area, while the labels of that axis hang inside. The plot area then keeps [`CHART_LINES_UNTITLED_LABEL_TOP`] beyond the
/// title's room, without half a line of the value labels.
fn titled_below_inner_labels(chart: &Columns) -> bool {
    let titled = chart
        .axis_titles
        .sides(&chart.group)
        .and_then(|(_, bottom)| bottom)
        .is_some_and(|title| !title.overlay);
    titled
        && (hangs_inside(chart)
            || (chart.group.is_xy_values()
                && chart.plot_place == PlotPlace::Automatic
                && !chart.axis_forms.category_hidden))
        && !chart.axis_forms.high_labels
        && chart.category_crossing != Some(CategoryCrossing::Max)
}

/// The bottom of the plot area `plot` in `frame` whose category labels hang from the category
/// axis inside it, where the same labels below the plot area would put its bottom at `full`. With
/// the part `r` of the plot area below the axis, and distances from the frame's bottom, Word
/// puts the bottom at `p + (full - p - r × h) / (1 - r)`, `h` the frame's height below the plot
/// area's top and `p` the untitled `edge` of the plot area ([`SideLines::untitled_edge`]) less
/// [`CHART_LINES_UNTITLED_LABEL_TOP`], but never lower than without the labels.
fn bottom_for_inner_labels(
    axis: &ValueAxis,
    plot: Edges<Length>,
    (full, edge): (Length, Length),
    frame: Edges<Length>,
) -> Option<Length> {
    let pad = edge - CHART_LINES_UNTITLED_LABEL_TOP;
    let height = plot.bottom - plot.top;
    let depth = plot.bottom - axis.along((plot.bottom, plot.top), axis.crossing)?;
    let above = height - depth;
    if above <= Length::ZERO {
        return Some(plot.bottom);
    }
    let taken = (frame.bottom - plot.top)
        .checked_mul(depth.units())?
        .checked_div_round(height.units())?;
    let beyond = (frame.bottom - full - pad - taken)
        .checked_mul(height.units())?
        .checked_div_round(above.units())?;
    Some((plot.bottom).min(frame.bottom - pad - beyond))
}

/// Whether the category axis of `chart` turns its labels and ticks away from the plot area at the
/// far end of the value axis `axis`: where the file crosses the axes at the maximum, or a reversed
/// axis at its lowest value. An axis that ends at its crossing, such as at zero over values below
/// it, keeps them on the side of the lower values.
pub(super) fn turns_away_at_end(chart: &Columns, axis: &ValueAxis) -> bool {
    axis.crossing_at_end()
        && (axis.reversed || chart.category_crossing == Some(CategoryCrossing::Max))
}

/// Whether the y axis of the scatter or bubble chart `chart` turns its labels, ticks and title to
/// the right of the plot area, at the far end of the x axis `x_axis`: where the file crosses the
/// axes at the maximum, or a reversed x axis at its lowest value, as [`turns_away_at_end`] says of
/// the other axis.
pub(super) fn y_turns_away(chart: &Columns, x_axis: &ValueAxis) -> bool {
    x_axis.crossing_at_end()
        && (x_axis.reversed || chart.scatter_cross_between.y_crossing == CategoryCrossing::Max)
}

/// Whether a vertical 2-D chart's category labels stand above `plot.top` (`catAx crosses="max"`
/// with `nextTo` labels, or `catAx tickLblPos="high"`).
pub(super) fn category_labels_above(chart: &Columns, axis: &ValueAxis) -> bool {
    chart.data_table.is_none()
        && !chart.axis_forms.category_hidden
        && !chart.axis_forms.low_labels
        && (chart.axis_forms.high_labels || turns_away_at_end(chart, axis))
}

/// Exact position of the primary value axis line along the category run of `plot`.
fn value_axis_at(chart: &Columns, plot: Edges<Length>, direction: BarDirection) -> Length {
    use crate::chart::ValueCrossing;
    let base_reversed = match direction {
        BarDirection::Up => primary_value_at_right(chart),
        BarDirection::Right => chart.axis_forms.is_reversed(),
    };
    match chart.value_crossing {
        ValueCrossing::Start => direction.at_in(plot, Length::ZERO, base_reversed),
        ValueCrossing::Max => direction.at_in(plot, Length::ZERO, !base_reversed),
        ValueCrossing::At(at) => {
            let count = i64::try_from(chart.categories).unwrap_or(1).max(1);
            let steps = if chart.category_cross().both_mid() {
                (count - 1).max(1)
            } else {
                count
            };
            let offset = category_crossing_offset(direction.run(plot), at, steps);
            direction.at_in(plot, offset, base_reversed)
        }
    }
}

/// Distance along a category run `span` of `steps` intervals for `valAx crossesAt="at"` (1-based
/// category index, clamped to `[1, steps + 1]`).
fn category_crossing_offset(span: Length, at: Decimal, steps: i64) -> Length {
    let pow = i128::from(TENTHS)
        .checked_pow(at.exponent.unsigned_abs())
        .unwrap_or(1);
    let (num, scale) = if at.exponent >= 0 {
        (i128::from(at.digits).saturating_mul(pow), 1_i128)
    } else {
        (i128::from(at.digits), pow)
    };
    let k_minus_1 = (num - scale).clamp(0, i128::from(steps) * scale);
    let denom = i128::from(steps) * scale;
    if denom <= 0 {
        return Length::ZERO;
    }
    let units = (i128::from(span.units()) * k_minus_1 + denom / 2) / denom;
    Length::from_units(i64::try_from(units).unwrap_or(span.units()))
}

/// Whether a vertical 2-D chart's primary value axis stands on the right edge (`plot.right`)
/// because its category axis reverses order (`<c:orientation val="maxMin"/>`) without a secondary
/// right value axis.
pub(super) const fn primary_value_at_right(chart: &Columns) -> bool {
    chart.axis_forms.is_reversed() && chart.secondary_axis.is_none()
}

/// The direction in which a drawn chart's bars run from the category axis to their values.
/// The categories' bands share the plot area's other side, their **run**, from its start.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BarDirection {
    /// Up, as a column chart's bars stand: the value axis from the plot area's bottom up to
    /// its top, and the run from its left edge across to its right edge.
    Up,
    /// Right, as the bars of a horizontal bar chart lie: the value axis from the plot area's
    /// left edge across to its right edge, and the run from its bottom up to its top.
    Right,
}

impl BarDirection {
    /// The places in the plot area `plot` of the value axis' lowest and highest values, as
    /// [`ValueAxis::along`] takes them.
    fn values(self, plot: Edges<Length>) -> (Length, Length) {
        match self {
            Self::Up => (plot.bottom, plot.top),
            Self::Right => (plot.left, plot.right),
        }
    }

    /// The edges of the plot area `plot` at the value axis' two ends, the upper or the left
    /// one first.
    fn value_ends(self, plot: Edges<Length>) -> (Length, Length) {
        match self {
            Self::Up => (plot.top, plot.bottom),
            Self::Right => (plot.left, plot.right),
        }
    }

    /// The length of the run of the plot area `plot`.
    fn run(self, plot: Edges<Length>) -> Length {
        match self {
            Self::Up => plot.right - plot.left,
            Self::Right => plot.bottom - plot.top,
        }
    }

    /// The edges of the plot area `plot` at the run's two ends, the left or the upper one
    /// first.
    fn run_ends(self, plot: Edges<Length>) -> (Length, Length) {
        match self {
            Self::Up => (plot.left, plot.right),
            Self::Right => (plot.top, plot.bottom),
        }
    }

    /// The place `offset` along the run of the plot area `plot` from its start, mirrored from the
    /// opposite end when `reversed` is true.
    fn at_in(self, plot: Edges<Length>, offset: Length, reversed: bool) -> Length {
        match (self, reversed) {
            (Self::Up, false) => plot.left + offset,
            (Self::Up, true) => plot.right - offset,
            (Self::Right, false) => plot.bottom - offset,
            (Self::Right, true) => plot.top + offset,
        }
    }

    /// The edges of the part of the run of the plot area `plot` that starts `offset` from the
    /// run's start and is `length` long, the left or the upper one first, mirrored from the
    /// opposite end when `reversed` is true.
    fn part_in(
        self,
        plot: Edges<Length>,
        offset: Length,
        length: Length,
        reversed: bool,
    ) -> (Length, Length) {
        match (self, reversed) {
            (Self::Up, false) => {
                let start = plot.left + offset;
                (start, start + length)
            }
            (Self::Up, true) => {
                let start = plot.right - offset;
                (start - length, start)
            }
            (Self::Right, false) => {
                let start = plot.bottom - offset;
                (start - length, start)
            }
            (Self::Right, true) => {
                let start = plot.top + offset;
                (start, start + length)
            }
        }
    }

    /// The rectangle in `color` between the edges `run` along the run and the edges `values`
    /// along the value axis, each pair the left or the upper one first.
    fn rect(self, run: (Length, Length), values: (Length, Length), color: Rgb) -> Rect {
        let (top_left, bottom_right) = self.corners(run, values);
        Rect {
            x: top_left.x,
            y: top_left.y,
            width: bottom_right.x - top_left.x,
            height: bottom_right.y - top_left.y,
            color,
        }
    }

    /// The top left and the bottom right corner of the box between the edges `run` along the
    /// run and the edges `values` along the value axis, each pair the left or the upper one
    /// first.
    fn corners(self, run: (Length, Length), values: (Length, Length)) -> (Point, Point) {
        let ((x0, x1), (y0, y1)) = match self {
            Self::Up => (run, values),
            Self::Right => (values, run),
        };
        (Point { x: x0, y: y0 }, Point { x: x1, y: y1 })
    }
}

/// What paints the bars of a series: a color, a gradient over each bar's box, or an 8x8 preset
/// pattern tiled on the global 6.0 pt page grid.
#[derive(Clone)]
enum BarPaint<'a> {
    /// The paint of a series in a color ([`decisions::translucent_paint`]).
    Color(SolidPaint),
    /// The gradient of a series of a gradient fill.
    Gradient(Cow<'a, LinearGradient>),
    /// A preset 8x8 pattern fill (`<a:pattFill>`).
    Pattern(Cow<'a, PatternFill>),
}

/// Resolves `fill` for `category` into a [`BarPaint`] against `theme`, a solid color as the
/// target paints it (`quirks`), or `None` when a solid fill has no color.
fn bar_paint<'a>(
    fill: &'a SeriesFill,
    category: i64,
    (theme, quirks): (&ShapeTheme, &Quirks),
) -> Option<BarPaint<'a>> {
    bar_paint_styled(None, fill, category, (theme, quirks))
}

/// Resolves `fill` for `category` into a [`BarPaint`], upgrading automatic chart-style colors
/// through `theme.fill_style_linear_gradient` when `styled` is `Some((chart, series_idx))`.
fn bar_paint_styled<'a>(
    styled: Option<(&Columns, usize)>,
    fill: &'a SeriesFill,
    category: i64,
    (theme, quirks): (&ShapeTheme, &Quirks),
) -> Option<BarPaint<'a>> {
    let color = match fill {
        SeriesFill::Color(color) => color,
        SeriesFill::Gradient(gradient) => return Some(BarPaint::Gradient(Cow::Borrowed(gradient))),
        SeriesFill::Pattern(pattern) => return Some(BarPaint::Pattern(Cow::Borrowed(pattern))),
        SeriesFill::None => return None,
        SeriesFill::Points(colors) => colors.get(usize::try_from(category).ok()?)?,
        SeriesFill::BarPoints { points, .. } => {
            match points.get(usize::try_from(category).ok()?)? {
                BarPointFill::Color(color) => color,
                BarPointFill::Pattern(pattern) => {
                    return Some(BarPaint::Pattern(Cow::Borrowed(pattern)));
                }
                BarPointFill::None => return None,
            }
        }
    };
    if let Some((chart, series_idx)) = styled
        && let Some(fill_idx) = chart.style_fill_index
    {
        let auto = match fill {
            SeriesFill::Points(_) | SeriesFill::BarPoints { .. } => {
                usize::try_from(category).is_ok_and(|cat| chart.is_point_auto_fill(series_idx, cat))
            }
            _ => chart.is_series_auto_fill(series_idx),
        };
        if auto && let Some(grad) = theme.fill_style_linear_gradient(fill_idx, color) {
            return Some(BarPaint::Gradient(Cow::Owned(grad)));
        }
    }
    let color = color.resolve(&theme.colors)?;
    Some(BarPaint::Color(decisions::translucent_paint(quirks, color)))
}

/// Collects series-level explicit shadows or per-bar theme `effectStyleLst` shadows for `slot`.
fn collect_bar_shadow_casts<'a>(
    chart: &'a Columns,
    (slot, series_range): (usize, std::ops::Range<usize>),
    bar_bevels: &[(usize, usize, usize)],
    theme_shadow: Option<&'a OuterShadow>,
    casts: &mut Vec<(&'a OuterShadow, std::ops::Range<usize>)>,
) {
    match chart.series_shadows.get(slot).map(|s| &s.series) {
        Some(crate::chart::PointEffect::Own(Some(shadow))) => casts.push((shadow, series_range)),
        Some(crate::chart::PointEffect::Own(None)) => {}
        Some(crate::chart::PointEffect::Theme | crate::chart::PointEffect::Series) | None => {
            if let Some(shadow) = theme_shadow {
                for &(item_idx, _, _) in bar_bevels {
                    casts.push((shadow, item_idx..item_idx + 1));
                }
            }
        }
    }
}

/// Paints one bar rectangle, gradient, or pattern group from its `run` and `values` edges.
fn bar_paint_item(
    direction: BarDirection,
    run: (Length, Length),
    values: (Length, Length),
    (paint, theme): (BarPaint<'_>, &ShapeTheme),
) -> Option<Item> {
    match paint {
        BarPaint::Color(paint) => {
            Some(paint.layered_item(Item::Rect(direction.rect(run, values, paint.color))))
        }
        BarPaint::Gradient(gradient) => gradient
            .item(direction.corners(run, values), &theme.colors)
            .map(Item::Gradient),
        BarPaint::Pattern(pattern) => pattern_item(
            rect_commands(&direction.rect(run, values, Rgb::WHITE))?,
            &pattern,
            theme,
        ),
    }
}

/// Appends four non-overlapping axis-aligned rectangles stroking `rect`'s perimeter centered on
/// its edges at `width` in `paint`, laid over what is under them as one stroke
/// ([`SolidPaint::layered`]).
pub(super) fn push_rect_outline(
    rect: Edges<Length>,
    paint: SolidPaint,
    width: Length,
    items: &mut Vec<Item>,
) {
    if width <= Length::ZERO || rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let color = paint.color;
    let half = width.div_toward_zero(2);
    let other_half = width - half;
    let outer_left = rect.left - half;
    let outer_width = (rect.right + other_half) - outer_left;
    let mut sides = Vec::new();
    sides.push(Item::Rect(Rect {
        x: outer_left,
        y: rect.top - half,
        width: outer_width,
        height: width,
        color,
    }));
    sides.push(Item::Rect(Rect {
        x: outer_left,
        y: rect.bottom - half,
        width: outer_width,
        height: width,
        color,
    }));
    let inner_top = rect.top + other_half;
    let inner_height = (rect.bottom - half) - inner_top;
    if inner_height > Length::ZERO {
        sides.push(Item::Rect(Rect {
            x: outer_left,
            y: inner_top,
            width,
            height: inner_height,
            color,
        }));
        sides.push(Item::Rect(Rect {
            x: rect.right - half,
            y: inner_top,
            width,
            height: inner_height,
            color,
        }));
    }
    items.extend(paint.layered(sides));
}

/// Appends the solid fill of `look` across `rect` when `look` carries a resolvable fill, as the
/// target paints it (`quirks`, [`decisions::translucent_paint`]).
pub(super) fn push_box_fill(
    look: &ShapeLook,
    rect: Edges<Length>,
    (theme, quirks): (&ShapeTheme, &Quirks),
    items: &mut Vec<Item>,
) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let mut filled = Rect {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
        color: Rgb::WHITE,
    };
    if let Some(pattern) = look.pattern() {
        items.extend(
            rect_commands(&filled).and_then(|commands| pattern_item(commands, pattern, theme)),
        );
    } else if let Some(color) = look.fill(theme) {
        let paint = decisions::translucent_paint(quirks, color);
        filled.color = paint.color;
        items.push(paint.layered_item(Item::Rect(filled)));
    }
}

/// Paints a stroked `commands` path of `look` (`<a:ln><a:gradFill>`) inside `bounds` against
/// `theme`: opaque linear gradients become vector `Item::Gradient`, while translucent linear or
/// path gradients become `EffectPicture` images. Returns `None` when `look` carries no gradient
/// stroke.
pub(super) fn gradient_stroke_item(
    look: &ShapeLook,
    commands: Vec<PathCommand>,
    fill_rule: FillRule,
    bounds: Edges<Length>,
    theme: &ShapeTheme,
) -> Option<Item> {
    if let Ok(Some(resolved)) = look.resolve_line_effect_gradient(theme, bounds) {
        return shadow::effect_gradient_item(
            &resolved,
            &PathItem {
                commands,
                fill_rule,
                color: Rgb::BLACK,
            },
        );
    }
    look.line_gradient_item(theme, bounds, commands, fill_rule)
        .ok()
        .flatten()
}

/// Tight axis-aligned bounding box of all control/end points in `commands`, or `None` when empty.
pub(super) fn commands_bounds(commands: &[PathCommand]) -> Option<Edges<Length>> {
    let mut bounds: Option<Edges<Length>> = None;
    let mut include = |pt: Point| {
        bounds = Some(match bounds {
            Some(b) => Edges {
                left: b.left.min(pt.x),
                top: b.top.min(pt.y),
                right: b.right.max(pt.x),
                bottom: b.bottom.max(pt.y),
            },
            None => Edges {
                left: pt.x,
                top: pt.y,
                right: pt.x,
                bottom: pt.y,
            },
        });
    };
    for cmd in commands {
        match *cmd {
            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => include(p),
            PathCommand::QuadTo(p1, p2) => {
                include(p1);
                include(p2);
            }
            PathCommand::CubicTo(p1, p2, p3) => {
                include(p1);
                include(p2);
                include(p3);
            }
            PathCommand::Close => {}
        }
    }
    bounds
}

/// Appends the centered perimeter stroke of `look` around `rect` when `look` carries a line, as
/// the target paints it (`quirks`, [`decisions::translucent_paint`]).
pub(super) fn push_box_border(
    look: &ShapeLook,
    rect: Edges<Length>,
    (theme, quirks): (&ShapeTheme, &Quirks),
    items: &mut Vec<Item>,
) {
    let Some((rgb, opacity, width)) = look.line(theme) else {
        return;
    };
    if look.has_line_gradient(theme) {
        let outer = look.stroke_gradient_box(rect, width);
        let half = outer.right - rect.right;
        let stroke_w = half * 2;
        let outer_rect = Rect {
            x: outer.left,
            y: outer.top,
            width: outer.right - outer.left,
            height: outer.bottom - outer.top,
            color: Rgb::BLACK,
        };
        let Some(mut ring) = rect_commands(&outer_rect) else {
            return;
        };
        if rect.width() > stroke_w && rect.height() > stroke_w {
            let inner = Rect {
                x: rect.left + half,
                y: rect.top + half,
                width: rect.width() - stroke_w,
                height: rect.height() - stroke_w,
                color: Rgb::BLACK,
            };
            if let Some(hole) = rect_commands(&inner) {
                ring.extend(hole);
            }
        }
        items.extend(gradient_stroke_item(
            look,
            ring,
            FillRule::EvenOdd,
            outer,
            theme,
        ));
        return;
    }
    let paint = decisions::translucent_paint(quirks, (rgb, opacity));
    push_rect_outline(rect, paint, width, items);
}

/// The path of `commands` filled with `pattern` as a shape's pattern fill is, with its colors
/// resolved against `theme`, or `None` when a color does not resolve.
pub(super) fn pattern_item(
    commands: Vec<PathCommand>,
    pattern: &PatternFill,
    theme: &ShapeTheme,
) -> Option<Item> {
    let image = super::pattern_fills::picture(pattern, &theme.colors)?;
    Some(super::pattern_fills::tiling(
        commands,
        FillRule::NonZero,
        image,
    ))
}

/// The items `items` of a chart as Word for Windows writes them: each filled rectangle as a path
/// of the same outline, since the PDF writer moves the rectangles of a page and not its paths,
/// and each glyph run moved across by the offset of a text object of the page that starts at its
/// first glyph ([`TextObject::written_start_of`]). A run turned by another angle than quarter
/// turns stays, since Word writes its glyphs as outlines.
pub(super) fn written(items: Vec<Item>, writer: &ChartWriter<'_>) -> Vec<Item> {
    items
        .into_iter()
        .map(|item| match item {
            Item::Rect(rect) => match rect_commands(&rect) {
                Some(commands) => Item::Path(PathItem {
                    commands,
                    color: rect.color,
                    fill_rule: FillRule::NonZero,
                }),
                None => Item::Rect(rect),
            },
            Item::Glyphs(mut run) => {
                write_run(&mut run, writer);
                Item::Glyphs(run)
            }
            Item::Group(mut group) => {
                group.items = written(group.items, writer);
                Item::Group(group)
            }
            other => other,
        })
        .collect()
}

/// What writes the text of a chart as text objects of the page.
pub(super) struct ChartWriter<'a> {
    /// The layout device.
    pub(super) device: &'a Device,
    /// The width of a glyph of a font in whole thousandths of an em, as the writer has it.
    pub(super) width: &'a dyn Fn(FontId, u32) -> Option<u16>,
}

/// Moves the glyphs of the level or quarter-turned `run` to where the writer draws them, as one
/// text object: each on the dot nearest to its place from the first glyph, and from there by the
/// writer's own corrections ([`TextObject::draw`]). A level run whose glyphs stand on the writer's
/// steps already, as those of the chart's title do, keeps them there, and one turned by another
/// angle than quarter turns keeps its places.
fn write_run(run: &mut GlyphRun, writer: &ChartWriter<'_>) {
    let level = run.turn.is_none_or(|turn| turn.yx == 0);
    let upright = run.turn.is_some_and(|turn| turn.xx == 0);
    let Some(&Glyph { x, y, .. }) = run.glyphs.first() else {
        return;
    };
    if !level && !upright {
        return;
    }
    let page = TextObject::of(writer.device);
    // The writer counts along the line, which an upright text runs up or down the page.
    let mut object = if level {
        page.clone()
    } else {
        page.clone().without_start_offset()
    };
    let up = run.glyphs.last().is_some_and(|last| last.y < y);
    let along = |glyph: &Glyph| match (level, up) {
        (true, _) => glyph.x - x,
        (false, true) => y - glyph.y,
        (false, false) => glyph.y - y,
    };
    let from = if level { x } else { Length::ZERO };
    let stepped = level && run.glyphs.iter().all(|glyph| page.on_steps(along(glyph)));
    for glyph in &run.glyphs {
        let width = (writer.width)(run.font, glyph.id);
        let reach = along(glyph);
        let reach = if stepped {
            reach
        } else {
            writer.device.snap(reach)
        };
        object.push_at(from + reach, Length::ZERO, (run.size, run.size), width);
    }
    let across = page.written_start_between(x);
    let drawn = object.draw();
    let first = drawn.first().copied().unwrap_or(from);
    for (glyph, place) in run.glyphs.iter_mut().zip(drawn) {
        (glyph.x, glyph.y) = match (level, up) {
            (true, _) => (across + (place - first), glyph.y),
            (false, true) => (across, y - place),
            (false, false) => (across, y + place),
        };
    }
}

/// The outline of the rectangle `rect`, or `None` when it has no area.
pub(super) fn rect_commands(rect: &Rect) -> Option<Vec<PathCommand>> {
    if rect.width <= Length::ZERO || rect.height <= Length::ZERO {
        return None;
    }
    let (left, top) = (rect.x, rect.y);
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    Some(vec![
        PathCommand::MoveTo(Point { x: left, y: top }),
        PathCommand::LineTo(Point { x: right, y: top }),
        PathCommand::LineTo(Point {
            x: right,
            y: bottom,
        }),
        PathCommand::LineTo(Point { x: left, y: bottom }),
        PathCommand::Close,
    ])
}

/// What a chart's numbers ask of its automatic value axis ([`ValueAxis::of`]), each a count of
/// 10^`exponent`.
struct AxisNeeds {
    /// The power of ten that the counts count.
    exponent: i32,
    /// The lowest value that the axis must reach: the smallest value with its headroom.
    low: i128,
    /// The highest value that the axis must reach: the largest value with its headroom.
    high: i128,
    /// What the axis sets: its lowest value, its highest value and its major unit.
    set: [Option<i128>; 3],
}

impl AxisNeeds {
    /// The needs of `values` with what the axis sets `set`, counted [`HEADROOM_PLACES`] below
    /// the lowest power of ten of their numbers; when `clamp_unit` is set, automatic ends stay
    /// within `[-1, 1]`; without `headroom`, the automatic ends are the values' own, or zero.
    fn of(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        (clamp_unit, headroom, allow_nonzero): (bool, bool, bool),
    ) -> Option<Self> {
        let all = values
            .clone()
            .chain(set.min)
            .chain(set.max)
            .chain(set.major_unit);
        let min_exp = all.clone().map(|d| d.exponent).min()?;
        let max_top = all
            .filter(|d| d.digits != 0)
            .map(decimal_top_power)
            .chain(clamp_unit.then_some(0))
            .max();
        let clamped_min = max_top.map_or(min_exp, |top| {
            min_exp.max(top.saturating_sub(DECIMAL_SCALE_PRECISION))
        });
        let base_exp = if clamp_unit {
            clamped_min.min(0)
        } else {
            clamped_min
        };
        let exponent = base_exp.checked_sub_unsigned(HEADROOM_PLACES)?;
        let count = |d: Decimal| scale_decimal_to(d, exponent);
        let counts = values.map(count).collect::<Option<Vec<_>>>()?;
        let (least, most) = (*counts.iter().min()?, *counts.iter().max()?);
        let set_count = |d: Option<Decimal>| d.map_or(Some(None), |d| count(d).map(Some));
        let set_min = set_count(set.min)?;
        let set_max = set_count(set.max)?;
        let set_unit = set_count(set.major_unit)?;
        let (low, high) = if headroom {
            need_bounds(
                (least, most),
                (set_min, set_max),
                (exponent, clamp_unit, allow_nonzero),
            )?
        } else {
            (least.min(0), most.max(0))
        };
        Some(Self {
            exponent,
            low,
            high,
            set: [set_min, set_max, set_unit],
        })
    }

    /// The major unit, and the axis' lowest and highest values and the units between them at
    /// it: the set unit, or the smallest automatic one for which the needed span
    /// `eff_high - eff_low` fits in at most `most` units.
    fn unit_and_ends(&self, most: i64) -> Option<(i128, (i128, i128, i128))> {
        if let [_, _, Some(unit)] = self.set {
            return Some((unit, self.ends(unit)?));
        }
        let eff_low = self.set[0].unwrap_or(self.low);
        let eff_high = self.set[1].unwrap_or(self.high);
        let need_span = eff_high.checked_sub(eff_low)?;
        if need_span <= 0 {
            return None;
        }
        let most = i128::from(most);
        (0_u32..)
            .map_while(|power| i128::from(TENTHS).checked_pow(power))
            .flat_map(|power| {
                CHART_AXIS_UNITS.map(|multiple| power.checked_mul(i128::from(multiple)))
            })
            .map_while(std::convert::identity)
            .find_map(|unit| {
                let limit = unit.checked_mul(most)?;
                let fits = need_span <= limit
                    || within_tolerance_at(need_span.checked_sub(limit)?, self.exponent);
                fits.then(|| Some((unit, self.ends(unit)?)))?
            })
    }

    /// The axis' lowest and highest values at `unit`, and the units between them, rounded up;
    /// `None` when the highest does not lie above the lowest. When one bound is explicit and the
    /// other is automatic, ticks anchor at the explicit bound and step outward by whole `unit`
    /// multiples to cover the automatic bound (`low = set_high - ceil((set_high - low) / unit) *
    /// unit`, mirroring `high = set_low + ceil((high - set_low) / unit) * unit`), ignoring
    /// IEEE-754 double serialization noise within [`CHART_AXIS_STEP_TOLERANCE`].
    fn ends(&self, unit: i128) -> Option<(i128, i128, i128)> {
        let [set_low, set_high, _] = self.set;
        let (low, high) = match (set_low, set_high) {
            (Some(low), Some(high)) => (low, high),
            (Some(low), None) => (low, snap_up_from(low, self.high, unit, self.exponent)?),
            (None, Some(high)) => (snap_down_from(high, self.low, unit, self.exponent)?, high),
            (None, None) => {
                let low = self.low.div_euclid(unit).checked_mul(unit)?;
                (low, snap_up_from(low, self.high, unit, self.exponent)?)
            }
        };
        let units = units_up(high.checked_sub(low)?, unit)?;
        (high > low).then_some((low, high, units))
    }

    /// A count as a decimal, without the count's trailing zeros: a cache that writes a value
    /// with 17 digits, such as `4.4000000000000004`, counts every value at a power of ten so
    /// low that the axis' ends, as counts, need more digits than a decimal holds, and only
    /// their zeros do.
    fn decimal(&self, digits: i128) -> Option<Decimal> {
        let ten = i128::from(TENTHS);
        let (mut digits, mut exponent) = (digits, self.exponent);
        while digits != 0 && digits % ten == 0 {
            digits /= ten;
            exponent = exponent.checked_add(1)?;
        }
        Some(
            Decimal {
                digits: i64::try_from(digits).ok()?,
                exponent,
            }
            .normalized(),
        )
    }
}

/// The most major units whose labels' single lines, each `line` high, fit a plot area of
/// `height` less [`CHART_AXIS_LABEL_ROOM`]: at least one, and at most [`CHART_AXIS_STEPS`].
fn room_units(height: Length, line: Length) -> i64 {
    if line <= Length::ZERO {
        return CHART_AXIS_STEPS;
    }
    (height - CHART_AXIS_LABEL_ROOM)
        .units()
        .div_euclid(line.units())
        .clamp(1, CHART_AXIS_STEPS)
}

/// The most major units of a value axis in `height`, the front of a 3-D figure or, for a deleted
/// axis, a plot area without category labels below it, where a single line of the axis' labels or
/// of the chart text is `line` high: as many as leave room for [`CHART_AXIS_SPARE_LINES`] more
/// lines, at least one, and at most [`CHART_AXIS_STEPS`].
fn spare_room_units(height: Length, line: Length) -> i64 {
    if line <= Length::ZERO {
        return CHART_AXIS_STEPS;
    }
    (height.units().div_euclid(line.units()) - CHART_AXIS_SPARE_LINES).clamp(1, CHART_AXIS_STEPS)
}

/// The units of `unit` in `span`, rounded up.
fn units_up(span: i128, unit: i128) -> Option<i128> {
    Some(span.checked_add(unit.checked_sub(1)?)?.div_euclid(unit))
}

/// Whole `unit` steps covering `span`, ignoring a positive overshoot within
/// [`CHART_AXIS_STEP_TOLERANCE`] (`2e-14`) such as IEEE-754 double serialization noise
/// (`0.70000000000000007` over `0.1`).
fn units_up_tolerant(span: i128, unit: i128, exponent: i32) -> Option<i128> {
    let base = span.div_euclid(unit);
    let rem = span.rem_euclid(unit);
    if rem == 0 || within_tolerance_at(rem, exponent) {
        Some(base)
    } else {
        base.checked_add(1)
    }
}

/// Snaps `value` to exact `0` when `|value| < unit` and `|value|` lies within
/// [`CHART_AXIS_STEP_TOLERANCE`] at `exponent`.
fn snap_zero_residue(value: i128, unit: i128, exponent: i32) -> i128 {
    let abs = value.saturating_abs();
    if abs < unit && within_tolerance_at(abs, exponent) {
        0
    } else {
        value
    }
}

/// The smallest `anchor + k * unit` (`k >= 0`) at or above `target`, ignoring IEEE-754 noise
/// within [`CHART_AXIS_STEP_TOLERANCE`].
fn snap_up_from(anchor: i128, target: i128, unit: i128, exponent: i32) -> Option<i128> {
    let steps = units_up_tolerant(target.checked_sub(anchor)?, unit, exponent)?;
    let snapped = anchor.checked_add(steps.checked_mul(unit)?)?;
    Some(snap_zero_residue(snapped, unit, exponent))
}

/// The largest `anchor - k * unit` (`k >= 0`) at or below `target`, ignoring IEEE-754 noise
/// within [`CHART_AXIS_STEP_TOLERANCE`].
fn snap_down_from(anchor: i128, target: i128, unit: i128, exponent: i32) -> Option<i128> {
    let steps = units_up_tolerant(anchor.checked_sub(target)?, unit, exponent)?;
    let snapped = anchor.checked_sub(steps.checked_mul(unit)?)?;
    Some(snap_zero_residue(snapped, unit, exponent))
}

/// The headroom of [`CHART_AXIS_HEADROOM`] over a distance between values.
fn headroom(span: i128) -> Option<i128> {
    Some(span.checked_mul(i128::from(CHART_AXIS_HEADROOM - THOUSANDTHS))? / i128::from(THOUSANDTHS))
}

/// Whether positive `(inner, outer)` strictly exceeds [`CHART_AXIS_NONZERO_RATIO`] (`5/6`).
fn exceeds_nonzero_ratio(inner: i128, outer: i128) -> Option<bool> {
    let [num, den] = CHART_AXIS_NONZERO_RATIO.map(i128::from);
    Some(inner > 0 && outer > inner && inner.checked_mul(den)? > outer.checked_mul(num)?)
}

/// Whether a non-zero decimal `value` is strictly smaller than `unit` and its magnitude lies
/// within [`CHART_AXIS_STEP_TOLERANCE`] (`2e-14`), so floating-point residue near zero (such as
/// `-0.12000000000000001 + 6 * 0.020000000000000004 = 1.4e-17`) snaps to exact `0`.
fn within_step_tolerance(value: Decimal, unit: Decimal) -> bool {
    let abs = Decimal {
        digits: value.digits.saturating_abs(),
        exponent: value.exponent,
    };
    if abs >= unit {
        return false;
    }
    let (tol_digits, tol_exp) = CHART_AXIS_STEP_TOLERANCE;
    abs <= Decimal {
        digits: tol_digits,
        exponent: tol_exp,
    }
}

/// Whether a non-negative `delta * 10^exponent` lies within [`CHART_AXIS_STEP_TOLERANCE`].
fn within_tolerance_at(delta: i128, exponent: i32) -> bool {
    let (tol_digits, tol_exp) = CHART_AXIS_STEP_TOLERANCE;
    if exponent <= tol_exp {
        ten_power(tol_exp, exponent)
            .and_then(|scale| i128::from(tol_digits).checked_mul(scale))
            .is_some_and(|tol| delta <= tol)
    } else {
        ten_power(exponent, tol_exp)
            .and_then(|scale| delta.checked_mul(scale))
            .is_some_and(|scaled| scaled <= i128::from(tol_digits))
    }
}

/// Whole major-unit steps across `span` at `unit` (both counted in `10^exponent`), including a
/// final tick whose overshoot beyond `span` lies within [`CHART_AXIS_STEP_TOLERANCE`] (`2e-14`),
/// matching Word when explicit `c:max` and `c:majorUnit` carry IEEE-754 double rounding noise.
fn axis_step_count(span: i128, unit: i128, exponent: i32) -> Option<i64> {
    let base = span.div_euclid(unit);
    let rem = span.rem_euclid(unit);
    if rem == 0 {
        return i64::try_from(base).ok();
    }
    let deficit = unit.checked_sub(rem)?;
    let steps = if within_tolerance_at(deficit, exponent) {
        base.checked_add(1)?
    } else {
        base
    };
    i64::try_from(steps).ok()
}

/// Computes positive non-zero `(low_need, high_need)` when `least / eff_most > 5/6`:
/// `low = least - (eff_most - least) / 2` and `high = most + headroom(most - low)`.
fn nonzero_positive_bounds((least, most): (i128, i128), eff_most: i128) -> Option<(i128, i128)> {
    let low = least.checked_sub(eff_most.checked_sub(least)?.div_euclid(2))?;
    let high = most.checked_add(headroom(most.checked_sub(low)?)?)?;
    Some((low, high))
}

/// Computes automatic `(low, high)` bounds with headroom before optional `[-1, 1]` clamping.
fn raw_need_bounds(
    (least, most): (i128, i128),
    (set_min, set_max): (Option<i128>, Option<i128>),
    allow_nonzero: bool,
) -> Option<(i128, i128)> {
    let eff_most = set_max.unwrap_or(most);
    if allow_nonzero && set_min.is_none() && exceeds_nonzero_ratio(least, eff_most)? {
        return nonzero_positive_bounds((least, most), eff_most);
    }
    let eff_least = set_min.unwrap_or(least);
    if allow_nonzero
        && set_max.is_none()
        && exceeds_nonzero_ratio(most.checked_neg()?, eff_least.checked_neg()?)?
    {
        let (high_neg, low_neg) = nonzero_positive_bounds(
            (most.checked_neg()?, least.checked_neg()?),
            eff_least.checked_neg()?,
        )?;
        return Some((low_neg.checked_neg()?, high_neg.checked_neg()?));
    }
    Some((
        low_need(least, set_max.unwrap_or_else(|| most.max(0)))?,
        high_need(most, set_min.unwrap_or_else(|| least.min(0)))?,
    ))
}

/// Automatic `(low, high)` bounds with headroom, applying [`CHART_AXIS_NONZERO_RATIO`] (`5/6`) on
/// unstacked single-sign data (`allow_nonzero`) and explicit-bound headroom (`set_min` / `set_max`),
/// optionally clamped to `[-1, 1]` at `exponent`.
fn need_bounds(
    data: (i128, i128),
    explicit: (Option<i128>, Option<i128>),
    (exponent, clamp_unit, allow_nonzero): (i32, bool, bool),
) -> Option<(i128, i128)> {
    let (low, high) = raw_need_bounds(data, explicit, allow_nonzero)?;
    if !clamp_unit {
        return Some((low, high));
    }
    let one = ten_power(0, exponent)?;
    Some((low.max(-one), high.min(one)))
}

/// The highest value that an axis must reach for values up to `most` above `base_low`: the
/// largest value and its headroom over `most - base_low`, and zero when no value is above zero.
fn high_need(most: i128, base_low: i128) -> Option<i128> {
    if most > 0 {
        most.checked_add(headroom(most.checked_sub(base_low)?.max(0))?)
    } else {
        Some(0)
    }
}

/// The lowest value that an axis must reach for values down to `least` below `base_high`: the
/// smallest value less its headroom over `base_high - least`, and zero when no value is below zero.
fn low_need(least: i128, base_high: i128) -> Option<i128> {
    if least < 0 {
        least.checked_sub(headroom(base_high.checked_sub(least)?.max(0))?)
    } else {
        Some(0)
    }
}

/// Zero as a decimal.
pub(super) const ZERO: Decimal = Decimal {
    digits: 0,
    exponent: 0,
};

/// The non-blank values of the chart's series, all together.
fn values(chart: &Columns) -> impl Iterator<Item = Decimal> + Clone + '_ {
    chart
        .series
        .iter()
        .flat_map(|s| s.values.iter().copied().flatten())
}

/// The value-axis inputs from `chart`'s bar series: stacked outer ends when `stacked` is set,
/// else raw non-blank bar values.
fn axis_bar_values(chart: &Columns, stacked: bool) -> Option<Vec<Decimal>> {
    if stacked {
        return Some(bars::stacked_segments(chart)?.outer_ends().collect());
    }
    let mut vals: Vec<Decimal> = chart
        .bar_series()
        .iter()
        .flat_map(|s| s.values.iter().copied().flatten())
        .collect();
    vals.extend(error_bars::error_bar_axis_values(
        chart.bar_series(),
        &chart.series_error_bars,
    ));
    vals.extend(trendlines::trendline_axis_values(
        chart.bar_series(),
        None,
        chart.backward_categories,
        &chart.series_trendlines,
    ));
    Some(vals)
}

/// Value-axis inputs for a slice of line series under `stacking`: stacked cumulative values when
/// stacked, else raw non-blank values plus error-bar endpoints.
fn line_slice_axis_values(
    series: &[crate::chart::Series],
    error_bars: &[Option<crate::chart::ErrorBars>],
    stacking: BarStacking,
    categories: usize,
) -> Option<Vec<Decimal>> {
    if stacking != BarStacking::Clustered {
        return Some(
            bars::group_stacked_line_values(series, stacking, categories)?
                .into_iter()
                .flatten()
                .flatten()
                .collect(),
        );
    }
    let mut vals: Vec<Decimal> = series
        .iter()
        .flat_map(|s| s.values.iter().copied().flatten())
        .collect();
    vals.extend(error_bars::error_bar_axis_values(series, error_bars));
    Some(vals)
}

/// The value axes of the columns and of the second group of the combination chart `chart`, whose
/// axes are `primary` and `secondary`.
fn combo_axes<'a>(
    chart: &Columns,
    (primary, secondary): (&'a ValueAxis, Option<&'a ValueAxis>),
) -> (&'a ValueAxis, &'a ValueAxis) {
    let secondary = secondary.unwrap_or(primary);
    if chart.group.bars_on_secondary() {
        (secondary, primary)
    } else {
        (primary, secondary)
    }
}

/// Selects the value axis for line series `index` (`secondary` for the second `<c:lineChart>`
/// group in a dual-axis line chart, `primary` otherwise).
pub(super) fn line_axis_for<'a>(
    chart: &Columns,
    index: usize,
    primary: &'a ValueAxis,
    secondary: Option<&'a ValueAxis>,
) -> &'a ValueAxis {
    match chart.group {
        ChartGroup::Lines {
            secondary: Some((start, _)),
            ..
        } if index >= start => secondary.unwrap_or(primary),
        _ => primary,
    }
}

/// The value-axis inputs from `chart`'s line series: cumulative stacked values when `stacked` is
/// set, else raw non-blank line values.
fn axis_line_values(chart: &Columns, stacked: bool) -> Option<Vec<Decimal>> {
    if stacked {
        return Some(
            bars::stacked_line_values(chart)?
                .into_iter()
                .flatten()
                .flatten()
                .collect(),
        );
    }
    let offset = match chart.group {
        ChartGroup::Combo { bar_count, .. } => bar_count,
        _ => 0,
    };
    let err_slice = chart.series_error_bars.get(offset..).unwrap_or(&[]);
    let tl_slice = chart.series_trendlines.get(offset..).unwrap_or(&[]);
    let mut vals: Vec<Decimal> = chart
        .line_series()
        .iter()
        .flat_map(|s| s.values.iter().copied().flatten())
        .collect();
    vals.extend(error_bars::error_bar_axis_values(
        chart.line_series(),
        err_slice,
    ));
    vals.extend(trendlines::trendline_axis_values(
        chart.line_series(),
        None,
        chart.backward_categories,
        tl_slice,
    ));
    Some(vals)
}

/// `a` + `b`, with as many of its highest digits as a decimal holds ([`within_digits`]).
pub(super) fn sum(a: Decimal, b: Decimal) -> Option<Decimal> {
    if a.digits == 0 {
        return Some(b.normalized());
    }
    if b.digits == 0 {
        return Some(a.normalized());
    }
    let max_top = decimal_top_power(a).max(decimal_top_power(b));
    let low = a
        .exponent
        .min(b.exponent)
        .max(max_top.saturating_sub(DECIMAL_SCALE_PRECISION));
    let total = scale_decimal_to(a, low)?.checked_add(scale_decimal_to(b, low)?)?;
    let (digits, exponent) = within_digits(total, low)?;
    Some(Decimal { digits, exponent }.normalized())
}

/// `digits` × 10^`exponent` with as many of its highest digits as 64 bits hold, the rest
/// rounded half away from zero: a cache's 17 digits of a value and a value of other powers of
/// ten can sum to more.
pub(super) fn within_digits(digits: i128, exponent: i32) -> Option<(i64, i32)> {
    let fits = |drop: u32| {
        i128::from(TENTHS)
            .checked_pow(drop)
            .and_then(|power| digits.checked_div(power))
            .is_some_and(|kept| i64::try_from(kept).is_ok())
    };
    let drop = (0..=u32::MAX).find(|&drop| fits(drop))?;
    let power = i128::from(TENTHS).checked_pow(drop)?;
    let rest = digits.checked_rem(power)?.checked_abs()?;
    let away = if rest.checked_mul(2)? >= power {
        digits.signum()
    } else {
        0
    };
    let kept = digits.checked_div(power)?.checked_add(away)?;
    Some((
        i64::try_from(kept).ok()?,
        exponent.checked_add(i32::try_from(drop).ok()?)?,
    ))
}

/// −`value`, or `None` for the lowest digits, which have no opposite.
pub(super) fn negated(value: Decimal) -> Option<Decimal> {
    Some(Decimal {
        digits: value.digits.checked_neg()?,
        exponent: value.exponent,
    })
}

/// `value` × `length` / `whole` for two decimals, rounded toward zero. The product of the
/// decimals counts in `i128`, beyond the range of a length.
pub(super) fn share(length: Length, value: Decimal, whole: Decimal) -> Option<Length> {
    if whole.digits == 0 {
        return None;
    }
    if value.digits == 0 || length == Length::ZERO {
        return Some(Length::ZERO);
    }
    let len_digits = i32::try_from(length.units().unsigned_abs().ilog10()).unwrap_or(0) + 1;
    let val_top = decimal_top_power(value);
    let whole_top = decimal_top_power(whole);
    if val_top.saturating_add(len_digits) < whole_top {
        return Some(Length::ZERO);
    }
    let max_top = val_top.max(whole_top);
    let prec =
        (i128::MAX.ilog10().cast_signed() - len_digits - 2).clamp(1, DECIMAL_SCALE_PRECISION);
    let low = value
        .exponent
        .min(whole.exponent)
        .max(max_top.saturating_sub(prec));
    let numerator = i128::from(length.units()).checked_mul(scale_decimal_to(value, low)?)?;
    let denominator = scale_decimal_to(whole, low)?;
    i64::try_from(numerator.checked_div(denominator)?)
        .ok()
        .map(Length::from_units)
}

/// A path item filled under the nonzero rule.
pub(super) fn path(commands: Vec<PathCommand>, color: Rgb) -> Item {
    Item::Path(PathItem {
        commands,
        color,
        fill_rule: FillRule::NonZero,
    })
}

/// The width that `width` gives: its own, or `styles` times the width of the theme's first line
/// style for the chart style's. `None` when the theme has no first line style.
fn line_width(width: StyleWidth, theme: &ShapeTheme, styles: i64) -> Option<Length> {
    match width {
        StyleWidth::Set(width) => Some(width),
        StyleWidth::Automatic => theme.line_width(1)?.checked_mul(styles),
    }
}

/// The items of each contiguous run of two or more non-blank points of a series line in `look`,
/// `width` wide, in `paint` and inside `clip` when there is one. An isolated point between blanks
/// draws no line stroke. `None` when a run's outlines have none ([`line_commands`]).
/// Paints all contiguous runs of a gradient-stroked line series (`<c:ser><c:spPr><a:ln><a:gradFill>`)
/// with `gradient` evaluated over the tight bounding box of the series' combined stroked outline.
fn filter_line_points(
    points: &[Option<(Point, Point)>],
    empty_date_slots: Option<&[bool]>,
    span_blanks: bool,
) -> Option<Vec<Option<(Point, Point)>>> {
    if span_blanks {
        Some(points.iter().copied().flatten().map(Some).collect())
    } else {
        empty_date_slots.map(|empty| {
            points
                .iter()
                .enumerate()
                .filter(|(slot, _)| !empty.get(*slot).copied().unwrap_or(false))
                .map(|(_, &pt)| pt)
                .collect()
        })
    }
}

fn gradient_line_runs_items(
    look: &LineLook,
    points: &[Option<(Point, Point)>],
    (empty_date_slots, span_blanks): (Option<&[bool]>, bool),
    width: Option<Length>,
    (gradient, theme, clip): (&LinearGradient, &ShapeTheme, Option<&GroupClip>),
) -> Option<Vec<Item>> {
    let Some(width) = width else {
        return Some(Vec::new());
    };
    let filtered = filter_line_points(points, empty_date_slots, span_blanks);
    let slice = filtered.as_deref().unwrap_or(points);
    let mut commands = Vec::new();
    for run in slice.split(Option::is_none) {
        let drawn: Vec<Point> = run
            .iter()
            .filter_map(|point| point.map(|(drawn, _)| drawn))
            .collect();
        if drawn.len() >= 2 {
            let shaped = smooth::form_points(look.form, drawn);
            commands.extend(line_commands(&shaped, width, look)?);
        }
    }
    let Some(bounds) = commands_bounds(&commands) else {
        return Some(Vec::new());
    };
    let corners = (
        Point {
            x: bounds.left,
            y: bounds.top,
        },
        Point {
            x: bounds.right,
            y: bounds.bottom,
        },
    );
    let Some(grad_item) = gradient
        .fill_path(commands, FillRule::NonZero, corners, &theme.colors)
        .map(Item::Gradient)
    else {
        return Some(Vec::new());
    };
    Some(vec![match clip {
        Some(clip) => Item::Group(Group::of_page(vec![grad_item], clip.clone())),
        None => grad_item,
    }])
}

/// Unwraps top-level clipped `GroupPlaces::Page` wrappers around line stroke runs so
/// `shadow::chart_items` can inspect their underlying `Path`/`Gradient` items while clipping
/// the emitted shadow group to the plot clip box.
fn unwrap_clipped_line_items(items: &[Item]) -> Vec<Item> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Item::Group(group)
                if group.clip.is_some() && group.places == f_office_paint::GroupPlaces::Page =>
            {
                out.extend(group.items.iter().cloned());
            }
            item => out.push(item.clone()),
        }
    }
    out
}

fn line_runs_items(
    look: &LineLook,
    points: &[Option<(Point, Point)>],
    (empty_date_slots, span_blanks): (Option<&[bool]>, bool),
    width: Option<Length>,
    (paint, clip): (SolidPaint, Option<&GroupClip>),
) -> Option<Vec<Item>> {
    let filtered = filter_line_points(points, empty_date_slots, span_blanks);
    let slice = filtered.as_deref().unwrap_or(points);
    let mut items = Vec::new();
    for run in slice.split(Option::is_none) {
        let drawn: Vec<Point> = run
            .iter()
            .filter_map(|point| point.map(|(drawn, _)| drawn))
            .collect();
        if drawn.len() >= 2 {
            items.extend(line_item(look, drawn, width, (paint, clip))?);
        }
    }
    Some(items)
}

/// The items of the series line of `look` through `points`, `width` wide, in `paint` and
/// inside `clip` when there is one: none for a series without a line, and `None` when its
/// outlines have none ([`line_commands`]).
fn line_item(
    look: &LineLook,
    points: Vec<Point>,
    width: Option<Length>,
    (paint, clip): (SolidPaint, Option<&GroupClip>),
) -> Option<Vec<Item>> {
    let Some(width) = width else {
        return Some(Vec::new());
    };
    let points = smooth::form_points(look.form, points);
    let line = paint.layered_item(path(line_commands(&points, width, look)?, paint.color));
    Some(vec![match clip {
        Some(clip) => Item::Group(Group::of_page(vec![line], clip.clone())),
        None => line,
    }])
}

/// The outlines of the series line of `look` through `points`, `width` wide, with round caps
/// and round joins: one line or the bands of its compound type ([`compound_edges`]), whole or
/// cut into the dashes of its dash. `None` when the dashes would be more than
/// [`MAX_CHART_LINE_DASHES`].
fn line_commands(points: &[Point], width: Length, look: &LineLook) -> Option<Vec<PathCommand>> {
    let half = width.div_toward_zero(2);
    let edges = compound_edges(look.compound, half);
    match (look.dash, edges.is_empty()) {
        (None, true) => Some(stroke::round_line(points, half)),
        (None, false) => Some(stroke::compound_round_line(points, half, &edges)),
        (Some(dash), _) => stroke::compound_round_dashes(
            points,
            half,
            &edges,
            &dash_lengths(dash, width)?,
            MAX_CHART_LINE_DASHES,
        ),
    }
}

/// The signed distances of the edges of the bands of a series line of the compound type
/// `compound`, `half` thick on each side, across it toward the normal `(-dy, dx)` of its
/// direction, two for each band in turn: the parts of a straight compound line
/// ([`compound_parts`]) from `-half` to `half`, each edge cut toward zero as a straight compound
/// line's. None for one line.
fn compound_edges(compound: CompoundLine, half: Length) -> Vec<Length> {
    let parts = compound_parts(compound);
    let total: i64 = parts.iter().sum();
    if parts.len() < 2 || total <= 0 {
        return Vec::new();
    }
    let mut used = 0;
    let mut edges = Vec::with_capacity(parts.len() + 1);
    for (index, part) in parts.iter().enumerate() {
        let low = (half * (2 * used)).div_toward_zero(total) - half;
        used += part;
        if index % 2 == 0 {
            edges.extend([low, (half * (2 * used)).div_toward_zero(total) - half]);
        }
    }
    edges
}

/// The lengths along a series line of the preset dash `dash` that are on and off in turn, for a
/// line `width` wide: the preset's dashes and gaps in widths of the line, each dash one width
/// shorter and each gap one width longer, so that a dash with its round caps covers its length
/// and a dot is a dash of length 0. `None` when a length leaves `Length`.
// quirk: ChartLineStrokes::StyleRound (src/quirks.rs)
fn dash_lengths(dash: LineDash, width: Length) -> Option<Vec<Length>> {
    (0..)
        .zip(dash.pattern())
        .map(|(index, &widths)| {
            let length = width.checked_mul(widths)?;
            if index % 2 == 0 {
                length.checked_sub(width)
            } else {
                length.checked_add(width)
            }
        })
        .collect()
}

/// The size of a marker: its own, or the chart style's, [`CHART_STYLE_MARKER_BASE`] points and
/// [`CHART_STYLE_MARKER_LINES`] times the width of the theme's first line style, cut to a whole
/// point.
fn marker_size(marker: &Marker, theme: &ShapeTheme) -> Option<Length> {
    if let Some(size) = marker.size {
        return Some(size);
    }
    let size = Length::from_points(CHART_STYLE_MARKER_BASE)?
        + theme.line_width(1)?.checked_mul(CHART_STYLE_MARKER_LINES)?;
    Length::from_points(size.units() / Length::UNITS_PER_POINT)
}

/// The kinds of a marker's parts, which take their size and their place on the layout device's
/// dots each in their own way ([`marker_span`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkerPart {
    /// A square or a circle.
    Whole,
    /// A diamond, a triangle, or the box of an x or a star.
    Even,
    /// The lines of an x or a star.
    Lines,
}

/// The start and the length of a marker's part on one axis of `device`, for a marker `size`
/// across whose outline is an odd number of dots wide (`odd_outline`) or not, around the series
/// point's exact place `point` on that axis. The marker's middle is the dot nearest to the
/// point; under an odd outline, the middle of the dot that holds the point, and for a point on
/// a dot the dot after it (`after`, across) or before it (down). With the size in whole dots, a
/// half up: a square or a circle is that size, one dot less under an odd outline, and starts
/// half the size in dots, a half up, before the middle; a diamond, a triangle and a box are the
/// size made even downward, around the middle; the lines of an x or a star are as long as the
/// box, one dot longer under an odd outline, around the middle.
fn marker_span(
    device: &Device,
    part: MarkerPart,
    size: Length,
    odd_outline: bool,
    (point, after): (Length, bool),
) -> (Length, Length) {
    let whole = device.count(size, Rounding::HalfUp);
    let half_dot = device.dots(1).div_toward_zero(2);
    let middle = match (odd_outline, after) {
        (false, _) => device.snap(point),
        (true, true) => device.dots(device.count(point, Rounding::Down)) + half_dot,
        (true, false) => device.dots(device.count(point, Rounding::Up)) - half_dot,
    };
    let odd = i64::from(odd_outline);
    let even = whole.div_euclid(2);
    let (reach, length) = match part {
        MarkerPart::Whole => (
            device.dots(device.count(size.div_toward_zero(2), Rounding::HalfUp)),
            device.dots(whole - odd),
        ),
        MarkerPart::Even => (device.dots(even), device.dots(even * 2)),
        MarkerPart::Lines => (
            device.dots(even) + if odd_outline { half_dot } else { Length::ZERO },
            device.dots(even * 2 + odd),
        ),
    };
    (middle - reach, length)
}

/// Interior paint of a chart marker: solid RGB or a linear gradient resolved against `theme`.
#[derive(Clone, Copy)]
pub(super) enum MarkerPaint<'a> {
    Solid(SolidPaint),
    Gradient(
        &'a LinearGradient,
        &'a f_office_drawingml::color::SchemeColors,
    ),
}

impl MarkerPaint<'_> {
    /// Emits the filled interior item for `commands` inside `bounds`.
    fn fill_item(self, commands: Vec<PathCommand>, bounds: (Point, Point)) -> Option<Item> {
        match self {
            Self::Solid(paint) => Some(paint.layered_item(path(commands, paint.color))),
            Self::Gradient(gradient, colors) => gradient
                .fill_path(commands, FillRule::NonZero, bounds, colors)
                .map(Item::Gradient),
        }
    }
}

/// The items of `marker` at a series point whose exact place is `point`: its fill, then its
/// outline with flat ends and round joins when it has one, each in its own color or the
/// series' (`series`, as the file gives it and as drawn), each as the target paints it
/// (`quirks`, [`decisions::translucent_paint`]), on the dots of `device` as [`marker_span`]
/// places each part. The x and the star are strokes of the outline without a fill, over a
/// filled and outlined square box when the marker has a fill of its own.
/// Resolves an explicit marker color or falls back to `automatic`.
fn marker_paint(
    color: Option<&DrawColor>,
    automatic: SolidPaint,
    theme: &ShapeTheme,
    quirks: &Quirks,
) -> Option<SolidPaint> {
    match color {
        Some(color) => color
            .resolve(&theme.colors)
            .map(|color| decisions::translucent_paint(quirks, color)),
        None => Some(automatic),
    }
}

fn marker_items(
    marker: &Marker,
    point: Point,
    series: (&DrawColor, SolidPaint),
    (theme, quirks): (&ShapeTheme, &Quirks),
    device: &Device,
) -> Vec<Item> {
    let automatic = marker
        .style_color
        .as_ref()
        .and_then(|color| color.resolve(&theme.colors))
        .map_or(series.1, |color| {
            decisions::translucent_paint(quirks, color)
        });
    let resolved =
        |color: &Option<DrawColor>| marker_paint(color.as_ref(), automatic, theme, quirks);
    let outline = match &marker.outline {
        Some(outline) => match (
            resolved(&outline.color),
            line_width(outline.width, theme, 1),
        ) {
            (Some(color), Some(width)) => Some((color, width)),
            _ => return Vec::new(),
        },
        None => None,
    };
    let Some(size) = marker_size(marker, theme) else {
        return Vec::new();
    };
    let interior = match &marker.gradient {
        Some(gradient) => MarkerPaint::Gradient(gradient, &theme.colors),
        None => match resolved(&marker.fill) {
            Some(color) => MarkerPaint::Solid(color),
            None => return Vec::new(),
        },
    };
    let width = outline.map_or(Length::ZERO, |(_, width)| width);
    let w = width.div_toward_zero(2);
    let edge = outline.map(|(color, _)| (color, w));
    let odd_outline = device.count(width, Rounding::HalfUp).rem_euclid(2) == 1;
    let span = |part: MarkerPart| {
        let (left, across) = marker_span(device, part, size, odd_outline, (point.x, true));
        let (top, down) = marker_span(device, part, size, odd_outline, (point.y, false));
        (
            Point { x: left, y: top },
            Point {
                x: left + across,
                y: top + down,
            },
        )
    };
    let has_fill = marker.fill.is_some() || marker.gradient.is_some();
    marker_symbol_items(marker.symbol, has_fill, span, interior, (outline, edge, w))
}

#[expect(
    clippy::type_complexity,
    reason = "grouped private marker stroke arguments for symbol dispatch"
)]
fn marker_symbol_items(
    symbol: MarkerSymbol,
    has_fill: bool,
    span: impl Fn(MarkerPart) -> (Point, Point),
    interior: MarkerPaint<'_>,
    (outline, edge, w): (
        Option<(SolidPaint, Length)>,
        Option<(SolidPaint, Length)>,
        Length,
    ),
) -> Vec<Item> {
    let middle = |(a, b): (Point, Point)| Point {
        x: a.x + (b.x - a.x).div_toward_zero(2),
        y: a.y + (b.y - a.y).div_toward_zero(2),
    };
    let square =
        |(a, b): (Point, Point)| vec![a, Point { x: b.x, y: a.y }, b, Point { x: a.x, y: b.y }];
    match symbol {
        MarkerSymbol::Circle => {
            let (a, b) = span(MarkerPart::Whole);
            let (center, r) = (middle((a, b)), (b.x - a.x).div_toward_zero(2));
            circle_items(center, r, interior, edge)
        }
        MarkerSymbol::X | MarkerSymbol::Star | MarkerSymbol::Plus => {
            let box_span = span(MarkerPart::Even);
            let mut items = if has_fill {
                outlined(&square(box_span), box_span, interior, edge)
            } else {
                Vec::new()
            };
            if let Some((paint, _)) = outline {
                let (a, b) = span(MarkerPart::Lines);
                let cmds = line_marker_commands(symbol, (a, b), w);
                if !cmds.is_empty() {
                    items.push(paint.layered_item(path(cmds, paint.color)));
                }
            }
            items
        }
        MarkerSymbol::Square => {
            let b = span(MarkerPart::Whole);
            outlined(&square(b), b, interior, edge)
        }
        MarkerSymbol::Diamond => {
            let (a, b) = span(MarkerPart::Even);
            let m = middle((a, b));
            let corners = [
                Point { x: m.x, y: a.y },
                Point { x: b.x, y: m.y },
                Point { x: m.x, y: b.y },
                Point { x: a.x, y: m.y },
            ];
            outlined(&corners, (a, b), interior, edge)
        }
        MarkerSymbol::Triangle => {
            let (a, b) = span(MarkerPart::Even);
            let corners = [
                Point {
                    x: middle((a, b)).x,
                    y: a.y,
                },
                b,
                Point { x: a.x, y: b.y },
            ];
            outlined(&corners, (a, b), interior, edge)
        }
        MarkerSymbol::Dash | MarkerSymbol::Dot => {
            let (a, b) = span(MarkerPart::Whole);
            let m = middle((a, b));
            let hh = (b.y - a.y).div_toward_zero(TENTHS);
            let x0 = if symbol == MarkerSymbol::Dash {
                a.x
            } else {
                m.x
            };
            let box_span = (
                Point { x: x0, y: m.y - hh },
                Point {
                    x: b.x,
                    y: m.y + hh,
                },
            );
            outlined(&square(box_span), box_span, interior, edge)
        }
    }
}

/// Stroke bands for an `X`, `Star`, or `Plus` marker inside `(a, b)` with half-width `w`.
fn line_marker_commands(
    symbol: MarkerSymbol,
    (a, b): (Point, Point),
    w: Length,
) -> Vec<PathCommand> {
    let mid_x = a.x + (b.x - a.x).div_toward_zero(2);
    let mid_y = a.y + (b.y - a.y).div_toward_zero(2);
    let mut strokes = match symbol {
        MarkerSymbol::Plus => vec![
            (Point { x: a.x, y: mid_y }, Point { x: b.x, y: mid_y }),
            (Point { x: mid_x, y: a.y }, Point { x: mid_x, y: b.y }),
        ],
        _ => vec![(a, b), (Point { x: a.x, y: b.y }, Point { x: b.x, y: a.y })],
    };
    if symbol == MarkerSymbol::Star {
        strokes.push((Point { x: mid_x, y: a.y }, Point { x: mid_x, y: b.y }));
    }
    strokes
        .into_iter()
        .filter_map(|(from, to)| stroke::band(from, to, w))
        .flatten()
        .collect()
}

/// The items of a circle marker around `center` with the radius `r`: a disc filled with `paint`,
/// then, when `edge` gives its paint and half width, a ring that wide on each side of its edge
/// in that paint, or one wider disc when an opaque solid fill matches the outline's paint.
pub(super) fn circle_items(
    center: Point,
    r: Length,
    paint: MarkerPaint<'_>,
    edge: Option<(SolidPaint, Length)>,
) -> Vec<Item> {
    let bounds = (
        Point {
            x: center.x - r,
            y: center.y - r,
        },
        Point {
            x: center.x + r,
            y: center.y + r,
        },
    );
    let Some((edge_paint, w)) = edge else {
        return paint
            .fill_item(stroke::disc(center, r).to_vec(), bounds)
            .into_iter()
            .collect();
    };
    if matches!(paint, MarkerPaint::Solid(fill) if fill == edge_paint && fill.opacity >= Opacity::FULL)
    {
        return vec![path(stroke::disc(center, r + w).to_vec(), edge_paint.color)];
    }
    let mut ring = stroke::disc(center, r + w).to_vec();
    ring.extend(stroke::disc(center, r - w));
    let mut items: Vec<Item> = paint
        .fill_item(stroke::disc(center, r).to_vec(), bounds)
        .into_iter()
        .collect();
    items.push(edge_paint.layered_item(Item::Path(PathItem {
        commands: ring,
        color: edge_paint.color,
        fill_rule: FillRule::EvenOdd,
    })));
    items
}

/// The shape of `corners` filled with `paint` over `bounds`, then, when `edge` gives its paint
/// and half width, its outline that wide on each side of its edge, with round joins, in that
/// paint.
fn outlined(
    corners: &[Point],
    bounds: (Point, Point),
    paint: MarkerPaint<'_>,
    edge: Option<(SolidPaint, Length)>,
) -> Vec<Item> {
    let mut shape: Vec<PathCommand> = corners
        .iter()
        .enumerate()
        .map(|(index, &corner)| {
            if index == 0 {
                PathCommand::MoveTo(corner)
            } else {
                PathCommand::LineTo(corner)
            }
        })
        .collect();
    shape.push(PathCommand::Close);
    let mut items: Vec<Item> = paint.fill_item(shape, bounds).into_iter().collect();
    if let Some((edge_paint, half)) = edge {
        items.push(
            edge_paint.layered_item(path(stroke::round_outline(corners, half), edge_paint.color)),
        );
    }
    items
}

/// Where the bars of a clustered chart lie along a run `span` long ([`BarDirection`]): one
/// band for each category, and in a band the bars of the series side by side with the overlap
/// between them and the gap shared on both sides of them. The run counts `parts`: in each
/// band, a hundred for each series, less the overlap between two neighbours, plus the gap, all
/// as percentages of a bar's thickness (ECMA-376 Part 1, 21.2.2.75 and 21.2.2.131).
struct Clusters {
    /// The file's gap between the bands, a percentage of a bar's thickness.
    gap: i64,
    /// The file's overlap of two neighbouring bars, a percentage of a bar's thickness.
    overlap: i64,
    /// The number of category intervals along `span` (`categories` for `between`, `categories - 1`
    /// for `midCat` when `categories > 1`).
    slots: i64,
    /// Whether categories sit at tick edges (`midCat`) so outer bars overhang `plot` and clip.
    mid_cat: bool,
    /// The run's length.
    span: Length,
    /// The run's parts.
    parts: i64,
    /// A bar's thickness, a hundred parts.
    thickness: Length,
}

impl Clusters {
    /// The bars of `chart` with the file's gap and overlap `(gap, overlap)` along a run `span`
    /// long. `None` when the file's overlap or gap makes the count of parts leave an `i64`,
    /// when the run has no parts, or when a bar's thickness does not fit in a length.
    fn of(chart: &Columns, (gap, overlap): (i64, i64), span: Length) -> Option<Self> {
        let series = i64::try_from(chart.bar_series().len()).ok()?;
        let categories = i64::try_from(chart.categories).ok()?;
        let mid_cat = chart.category_cross().both_mid() && categories > 1;
        let slots = if mid_cat { categories - 1 } else { categories };
        let overlaps = (series - 1).checked_mul(overlap)?;
        let band = (PERCENT * series).checked_sub(overlaps)?.checked_add(gap)?;
        let parts = slots.checked_mul(band).filter(|&parts| parts > 0)?;
        let thickness = span.checked_mul(PERCENT)?.div_toward_zero(parts);
        Some(Self {
            gap,
            overlap,
            slots,
            mid_cat,
            span,
            parts,
            thickness,
        })
    }

    /// How far the bar of the series `index` in the category `category` starts from the run's
    /// start. `None` when a product with the file's gap, overlap or counts does not fit in a
    /// length.
    fn start(&self, (category, index): (i64, i64)) -> Option<Length> {
        let band = if self.mid_cat {
            self.span
                .checked_mul(category.checked_mul(2)?.checked_sub(1)?)?
                .div_toward_zero(self.slots.checked_mul(2)?)
        } else {
            self.span.checked_mul(category)?.div_toward_zero(self.slots)
        };
        let gap = self
            .span
            .checked_mul(self.gap)?
            .div_toward_zero(self.parts.checked_mul(2)?);
        let beside = self
            .span
            .checked_mul(index)?
            .checked_mul(PERCENT.checked_sub(self.overlap)?)?
            .div_toward_zero(self.parts);
        Some(band + gap + beside)
    }
}

/// Whether a bar chart's items hold all of its data labels ([`DrawnParts::data_labels`]): it has
/// no labels of other kinds, and the labels of its values are drawn (`drawn`) or no series
/// shows them.
fn holds_all_data_labels(chart: &Columns, drawn: bool) -> bool {
    let shows_values = chart
        .series
        .iter()
        .any(|series| matches!(series.labels, SeriesLabels::Values(_)));
    !chart.other_labels && (drawn || !shows_values)
}

/// The lengths of a font's text that place a plot area and its labels: the win line of the
/// labels and the top of their font without a line gap, at their size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LabelLines {
    /// The labels' size, the length of their em.
    size: Length,
    /// The labels' win line.
    line: Length,
    /// The top of the labels' font without a line gap.
    top: Length,
    /// The top on the whole dots of the layout device, by which a label's baseline lies below
    /// the exact place of its line.
    dot_top: Length,
    /// The part of the face's single line above the baseline, which holds the line gap of a
    /// taller hhea line above the top.
    single_top: Length,
    /// The face's single line.
    single_line: Length,
    /// The face's taller line, the taller of its `hhea` line with its gap and its win line,
    /// without the room of a font made for East Asian text.
    taller_line: Length,
}

impl LabelLines {
    /// The part of the top in a band ([`CHART_LINES_BAND_ASCENT_PARTS`]).
    fn top_part(self) -> Length {
        self.top.div_toward_zero(CHART_LINES_BAND_ASCENT_PARTS)
    }

    /// One-sided length of a minor axis tick mark: a quarter of the labels' win ascent
    /// (`top / 4`, i.e., `3/4` of a major tick's [`Self::top_part`]).
    fn minor_tick(self) -> Length {
        self.top.div_toward_zero(2).div_toward_zero(2)
    }

    /// A band of chart text: a line and a part of the top.
    fn band(self) -> Length {
        self.line + self.top_part()
    }

    /// `per_thousand` thousandths of the line.
    fn of_line(self, per_thousand: i64) -> Option<Length> {
        Some(
            self.line
                .checked_mul(per_thousand)?
                .div_toward_zero(THOUSANDTHS),
        )
    }

    /// The room of a legend at the bottom or the top:
    /// [`CHART_LINES_LEGEND_PAD`] and [`CHART_LINES_LEGEND_ROOM`] of the line.
    fn legend_room(self) -> Option<Length> {
        Some(CHART_LINES_LEGEND_PAD + self.of_line(CHART_LINES_LEGEND_ROOM)?)
    }

    /// The distance of the plot area's edge from the frame's top without a title, or
    /// from the legend's room at the bottom when the category labels stand inside the plot
    /// area: [`CHART_LINES_UNTITLED_TOP`], or
    /// [`CHART_LINES_UNTITLED_LABEL_TOP`] and half a line when that is more.
    fn untitled_edge(self) -> Length {
        CHART_LINES_UNTITLED_TOP.max(CHART_LINES_UNTITLED_LABEL_TOP + self.line.div_toward_zero(2))
    }

    /// The gap from the end of each value label to the plot area: half a line
    /// ([`CHART_LINES_LABEL_GAP_LINE`]) and a part of the top.
    fn label_gap(self) -> Option<Length> {
        Some(self.of_line(CHART_LINES_LABEL_GAP_LINE)? + self.top_part())
    }

    /// How far a value label's baseline lies below the place of its value: the em and
    /// the win top less [`CHART_LINES_VALUE_BASELINE_DESCENTS`] win descents, over
    /// [`CHART_LINES_VALUE_BASELINE_PARTS`].
    fn value_baseline(self) -> Option<Length> {
        self.value_baseline_with(CHART_LINES_VALUE_BASELINE_DESCENTS)
    }

    /// How far a value label's baseline lies below the place of its value with `descents` win
    /// descents taken off the em and the win top, over [`CHART_LINES_VALUE_BASELINE_PARTS`],
    /// with the win top that this holds rounded to the layout device's dots ([`Self::dot_top`]).
    fn value_baseline_with(self, descents: i64) -> Option<Length> {
        let descents = (self.line - self.top).checked_mul(descents)?;
        let exact =
            (self.size + self.top - descents).div_toward_zero(CHART_LINES_VALUE_BASELINE_PARTS);
        Some(exact - self.top + self.dot_top)
    }

    /// How far a category label's line starts below the plot area:
    /// [`CHART_LINES_CATEGORY_TOP_PARTS`] parts of the win top.
    fn category_start(self) -> Option<Length> {
        self.top_part().checked_mul(CHART_LINES_CATEGORY_TOP_PARTS)
    }

    /// How far a category label's baseline lies below the plot area: its line's start
    /// ([`Self::category_start`]) and the win top on the layout device's dots.
    fn category_baseline(self) -> Option<Length> {
        Some(self.dot_top + self.category_start()?)
    }
}

/// The lines of the labels on two sides of a plot area, each at its own size.
#[derive(Clone, Copy)]
struct SideLines {
    /// The lines of the labels at the left (the value labels, also where they stand at the
    /// right), or `None` where the chart draws no such labels: the value labels of a deleted
    /// value axis or of one whose labels are none.
    left: Option<LabelLines>,
    /// The lines of the labels below.
    below: LabelLines,
    /// Whether the labels at the left are those of values, whose highest label reaches half its
    /// line above the plot area, and not the category labels of horizontal bars, which lie
    /// beside it.
    left_values: bool,
}

impl SideLines {
    /// Half a line of the value labels at the left, by which the highest one reaches above the
    /// plot area, or zero without value labels there.
    fn value_half_line(self) -> Length {
        if self.left_values {
            self.left_half_line()
        } else {
            Length::ZERO
        }
    }

    /// Half a line of the labels at the left, or zero without them.
    fn left_half_line(self) -> Length {
        self.left
            .map_or(Length::ZERO, |left| left.line.div_toward_zero(2))
    }

    /// The untitled edge of the value labels at the left ([`LabelLines::untitled_edge`]), or
    /// [`CHART_LINES_UNTITLED_TOP`] without them, which take no half line.
    fn untitled_edge(self) -> Length {
        self.left
            .filter(|_| self.left_values)
            .map_or(CHART_LINES_UNTITLED_TOP, LabelLines::untitled_edge)
    }

    /// The gap from the end of the widest label at the left to the plot area
    /// ([`LabelLines::label_gap`]), or `None` without labels at the left.
    fn left_gap(self) -> Option<Length> {
        self.left?.label_gap()
    }
}

/// Which of a drawn chart's parts that a warning can name its items hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DrawnParts {
    /// Whether they hold the axis labels, the title and the legend.
    pub(super) axes_and_legend: bool,
    /// Whether they hold the data labels of every series that shows them.
    pub(super) data_labels: bool,
    /// Whether they hold the outline of each slice of a pie that writes one.
    pub(super) slice_outlines: bool,
    /// What they show of the display units of the value axes.
    pub(super) units: UnitParts,
}

impl DrawnParts {
    /// The features of the chart that the items leave out, each as the feature that warns of it.
    pub(super) fn left_out(self) -> impl Iterator<Item = crate::Feature> {
        [
            (self.axes_and_legend, crate::Feature::ChartLabels),
            (self.data_labels, crate::Feature::DataLabels),
            (self.slice_outlines, crate::Feature::SliceOutline),
            (self.units.values, crate::Feature::DisplayUnits),
            (self.units.labels, crate::Feature::DisplayUnitLabel),
        ]
        .into_iter()
        .filter(|&(drawn, _)| !drawn)
        .map(|(_, feature)| feature)
    }
}

/// What the items of a chart show of the display units of its value axes ([`DrawnParts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UnitParts {
    /// Whether they show the values in the display units of the value axes that write them.
    pub(super) values: bool,
    /// Whether they hold the label of the display units of each value axis that shows one.
    pub(super) labels: bool,
}

impl UnitParts {
    /// The values in their units and every label of the units, or a chart without display
    /// units.
    pub(super) const ALL: Self = Self {
        values: true,
        labels: true,
    };
}

/// How the category labels below a plot area take their room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BelowLines {
    /// The room of the form in which they are drawn: wrapped, turned or cut.
    Drawn,
    /// The room of one upright line, whatever their form, of the value labels' band and part of
    /// the top ([`Layout::unit_side_lines`]): the plot area for which the target picks the
    /// automatic unit of a value axis, before it lays the labels out.
    One,
    /// No room: the plot area for which the target picks the automatic unit of a deleted value
    /// axis, as if no category labels stood below it, in the automatic layout of the frame also
    /// where the plot area has a manual inner box.
    Absent,
}

/// Whether the chart reserves room for secondary right value-axis labels at `plot.right`.
enum RightLabels {
    /// No shown secondary right value-axis labels.
    Absent,
    /// Secondary right value-axis labels reserving `widest_label + label_gap`.
    Shown(Length),
}

/// Dispatch result of [`Layout::special_chart_group`].
enum SpecialLayout {
    /// Chart group laid out by its own handler (`Pie`, `Doughnut`, or `Bars`).
    Handled(Option<(Vec<Item>, DrawnParts)>),
    /// Standard vertical column, line, or scatter chart.
    Standard,
}

impl Layout<'_> {
    /// The items of a clustered column chart in its box on the page, `frame`: the value
    /// axis' gridlines, the bars and the category axis' line in the plot area, which the rule
    /// that the target's quirk `ChartPlotArea` gives the chart places
    /// ([`crate::reader::settings::PlotRules::rule`]); `None` when a step gives no place, such
    /// as an axis whose numbers leave the digits of a decimal or a plot area without room in the
    /// frame, which the caller leaves out with a warning. Says too which of the chart's text the
    /// items hold ([`DrawnParts`]): F-Office draws the axis labels, the title and the legend only
    /// where the rule `FontLines` places them, and each only where its rules hold, and the data
    /// labels of the bars only where the target's quirk `ChartDataLabels` draws them. A chart
    /// whose value axis writes display units is laid out with the values that the target's quirk
    /// `ChartDisplayUnits` gives it ([`decisions::chart_units`]), and with the label of the units
    /// that the target's quirk `ChartUnitLabel` draws ([`decisions::chart_unit_label`]).
    pub(super) fn columns(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let units = decisions::chart_units(&self.context.quirks, chart);
        let values = units != ChartUnits::LeftOut;
        let (shown, labels) = match units {
            ChartUnits::Divided(mut divided) => {
                let labels = decisions::chart_unit_label(&self.context.quirks, &mut divided);
                (Cow::Owned(*divided), labels)
            }
            ChartUnits::Whole => (Cow::Borrowed(chart), true),
            ChartUnits::LeftOut => (Cow::Borrowed(chart), !chart.shows_unit_label()),
        };
        let (mut items, mut drawn) = self.columns_in_units(&shown, frame)?;
        if let Some(fill) = chart
            .area_picture
            .as_ref()
            .and_then(|fill| fill.item(frame))
        {
            items.insert(0, fill);
        }
        drawn.units = UnitParts { values, labels };
        Some((items, drawn))
    }

    /// The items of the clustered column chart `chart`, whose values are those that it shows,
    /// in its box on the page, `frame`, and which of its text they hold, as [`Self::columns`]
    /// says.
    fn columns_in_units(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let rule = decisions::chart_plot_rule(&self.context.quirks, chart)?;
        if let SpecialLayout::Handled(result) = self.special_chart_group(chart, rule, frame) {
            return result;
        }
        let (axis, secondary, mut plot) = match rule {
            // quirk: ChartPlotArea::DefaultChart (src/quirks.rs)
            PlotRule::DefaultChart => {
                let axis = ValueAxis::from_zero(chart)?;
                (axis, None, self.default_plot(chart, &axis, frame)?)
            }
            // quirk: ChartPlotArea::FontLines (src/quirks.rs)
            PlotRule::FontLines => self.font_line_axes_and_plot(chart, frame)?,
        };
        let legend_plot = self.legend_plot_for(chart, (&axis, secondary.as_ref()), plot, frame)?;
        let across = self.axis_across(chart, (&axis, frame), &mut plot)?;
        if plot.right <= plot.left || plot.bottom <= plot.top {
            return None;
        }
        let up = BarDirection::Up;
        let mut items = self.plot_area_fill(chart, plot);
        items.extend(self.secondary_gridlines(chart, secondary.as_ref(), plot));
        items.extend(self.minor_gridlines(chart, (&axis, up), plot));
        items.extend(self.gridlines(chart, (&axis, up), plot));
        match &across {
            Across::Values(x_axis, _) => {
                items.extend(self.x_minor_gridlines(chart, x_axis, plot));
                items.extend(self.x_gridlines(chart, x_axis, plot));
            }
            Across::Bands => items.extend(self.category_gridlines(chart, up, plot)),
        }
        items.extend(self.plot_area_border(chart, plot));
        let crossing = self.place(&axis, up.values(plot), axis.crossing)?;
        let (group, data_labels) = self.group_and_axes(
            chart,
            (&axis, secondary.as_ref(), across),
            (plot, frame),
            crossing,
        )?;
        items.extend(group);
        let ticks_up =
            turns_away_at_end(chart, &axis) || (axis.reversed && !axis.crossing_at_start());
        items.extend(self.ticks_across(chart, across, plot, (crossing, ticks_up)));
        let (tl_strokes, tl_labels) = self.chart_trendlines(
            chart,
            (&axis, secondary.as_ref(), across),
            (plot, frame, up),
        );
        items.extend(tl_strokes);
        let all_data_labels = holds_all_data_labels(chart, data_labels.is_some());
        items.extend(data_labels.into_iter().flatten());
        items.extend(tl_labels);
        // Only the plot area of the font's lines draws the axis labels, the title and the
        // legend.
        // quirk: ChartPlotArea::FontLines (src/quirks.rs)
        let axes_and_legend = rule == PlotRule::FontLines
            && self.chart_texts(
                chart,
                (&axis, secondary.as_ref(), across, plot, crossing),
                (legend_plot, frame),
                &mut items,
            );
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels: all_data_labels,
                slice_outlines: true,
                units: UnitParts::ALL,
            },
        ))
    }

    /// Dispatches chart groups that have their own plot layout (`Pie`, `Doughnut`, `Bars`,
    /// `Columns3D`), all of which require `PlotRule::FontLines`, returning
    /// [`SpecialLayout::Standard`] for vertical column/line/scatter charts.
    fn special_chart_group(
        &mut self,
        chart: &Columns,
        rule: PlotRule,
        frame: Edges<Length>,
    ) -> SpecialLayout {
        // quirk: ChartPlotArea::FontLines (src/quirks.rs)
        let allowed = rule == PlotRule::FontLines;
        match &chart.group {
            ChartGroup::Pie {
                first_angle,
                view,
                fills,
                outlines,
                labels,
                explosion,
                leaders,
            } => SpecialLayout::Handled(
                allowed
                    .then(|| {
                        self.pie(
                            chart,
                            (*first_angle, *view, (fills, outlines), *labels),
                            (explosion, leaders.as_deref()),
                            frame,
                        )
                    })
                    .flatten(),
            ),
            ChartGroup::Doughnut {
                first_angle,
                hole_size,
                ring_outlines,
            } => SpecialLayout::Handled(
                allowed
                    .then(|| self.doughnut(chart, (*first_angle, *hole_size, ring_outlines), frame))
                    .flatten(),
            ),
            ChartGroup::OfPie(of_pie) => {
                SpecialLayout::Handled(allowed.then(|| self.of_pie(chart, of_pie, frame)).flatten())
            }
            ChartGroup::Radar(radar) => {
                SpecialLayout::Handled(allowed.then(|| self.radar(chart, radar, frame)).flatten())
            }
            ChartGroup::Bars { gap, overlap, .. } => SpecialLayout::Handled(
                allowed
                    .then(|| self.horizontal_bars(chart, (*gap, *overlap), frame))
                    .flatten(),
            ),
            ChartGroup::Columns3D {
                horizontal,
                gap,
                gap_depth,
                stacking,
                depth_series,
                view,
                walls,
                shapes,
            } => SpecialLayout::Handled(
                allowed
                    .then(|| {
                        self.columns_3d(
                            chart,
                            columns_3d::Bars3dForm {
                                horizontal: *horizontal,
                                gap: *gap,
                                gap_depth: *gap_depth,
                                stacking: *stacking,
                                depth_series: *depth_series,
                                view: *view,
                                walls,
                                shapes,
                            },
                            frame,
                        )
                    })
                    .flatten(),
            ),
            ChartGroup::Scene3D(scene) => SpecialLayout::Handled(
                allowed
                    .then(|| self.scene_3d(chart, scene, frame))
                    .flatten(),
            ),
            ChartGroup::Columns { .. }
            | ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Bubble(_)
            | ChartGroup::Combo { .. } => SpecialLayout::Standard,
        }
    }

    /// The items of the chart group of `chart` in its plot area `plot` and of its axes' lines,
    /// the axis across at `crossing`, in painting order, and the data labels of a column chart
    /// on a target that draws them. A column chart paints its bars, the value axis and the axis
    /// across; a chart of lines or of scatter points paints its series' lines and markers in
    /// the place of the bars, or after the axis across on a target that paints it first
    /// ([`decisions::chart_axis_before_lines`]); a combination chart paints its columns before
    /// its lines.
    fn group_and_axes(
        &mut self,
        chart: &Columns,
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        (plot, frame): (Edges<Length>, Edges<Length>),
        crossing: Length,
    ) -> Option<(Vec<Item>, Option<Vec<Item>>)> {
        let axis_line = self.chart_rule(&chart.axis, (plot.left, plot.right), crossing);
        let mut items = Vec::new();
        match &chart.group {
            ChartGroup::Columns { gap, overlap, .. } => {
                let up = (axis, BarDirection::Up);
                items.extend(self.bars(chart, (*gap, *overlap), up, (plot, crossing)));
                items.extend(self.bar_error_bars(chart, (*gap, *overlap), up, plot));
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.data_labels(chart, (*gap, *overlap), up, (plot, frame))
                });
                items.extend(self.value_axis(chart, (axis, BarDirection::Up), plot));
                items.extend(axis_line);
                Some((items, data_labels))
            }
            // Horizontal bars, 3-D columns, pies, doughnuts, of-pies, and radars have their own layouts.
            ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Scene3D(_)
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. }
            | ChartGroup::OfPie(_)
            | ChartGroup::Radar(_) => Some((Vec::new(), None)),
            ChartGroup::Lines { looks, extras, .. } => {
                let mut lines = self.line_error_bars(chart, (axis, secondary, across), plot);
                lines.extend(self.series_lines(chart, looks, (axis, secondary, across), plot)?);
                if let Some(extras) = extras.as_deref() {
                    self.append_line_extras(chart, extras, (axis, plot, crossing), &mut lines)?;
                }
                self.append_lines_and_axes(
                    chart,
                    (axis, None),
                    plot,
                    (lines, axis_line),
                    &mut items,
                );
                if let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) {
                    items.extend(self.secondary_value_axis(sec, sec_axis, plot));
                }
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.line_data_labels(chart, looks, (axis, secondary), (plot, frame))
                });
                Some((items, data_labels))
            }
            ChartGroup::Areas {
                stacking,
                mid_cat,
                outlines,
                drop_lines,
            } => {
                let cross = crate::chart::CategoryCross::symmetric(*mid_cat);
                let areas = self.areas(
                    chart,
                    (axis, plot, crossing),
                    (0, *stacking, cross, outlines, drop_lines.as_deref()),
                )?;
                items.extend(areas);
                items.extend(self.value_axis(chart, (axis, BarDirection::Up), plot));
                items.extend(axis_line);
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.area_data_labels(chart, axis, (plot, frame), (0, *stacking, cross))
                });
                Some((items, data_labels))
            }
            ChartGroup::Scatter { .. } | ChartGroup::Bubble(_) => {
                self.xy_group_and_axes(chart, (axis, across), (plot, frame), axis_line)
            }
            ChartGroup::Combo {
                gap,
                overlap,
                bar_count,
                second,
                ..
            } => self.combo_group_and_axes(
                chart,
                (*gap, *overlap, *bar_count, second),
                (axis, secondary, across),
                (plot, frame, axis_line),
            ),
        }
    }

    fn xy_group_and_axes(
        &mut self,
        chart: &Columns,
        (axis, across): (&ValueAxis, Across<'_>),
        (plot, frame): (Edges<Length>, Edges<Length>),
        axis_line: Vec<Item>,
    ) -> Option<(Vec<Item>, Option<Vec<Item>>)> {
        let mut items = Vec::new();
        match &chart.group {
            ChartGroup::Scatter {
                looks, x_values, ..
            } => {
                let x_axis = match &across {
                    Across::Values(x_ax, _) => Some(x_ax),
                    Across::Bands => None,
                };
                let lines = self.series_lines(chart, looks, (axis, None, across), plot)?;
                self.append_lines_and_axes(
                    chart,
                    (axis, x_axis),
                    plot,
                    (lines, axis_line),
                    &mut items,
                );
                let context = self.context;
                let data_labels = x_axis.and_then(|x_ax| {
                    decisions::chart_data_labels(&context.quirks, || {
                        self.scatter_data_labels(
                            chart,
                            looks,
                            (axis, x_ax, x_values),
                            (plot, frame),
                        )
                    })
                });
                Some((items, data_labels))
            }
            ChartGroup::Bubble(bubble) => {
                let Across::Values(x_axis, _) = across else {
                    return None;
                };
                items.extend(axis_line);
                items.extend(self.value_axis_at_x(
                    chart,
                    (axis, BarDirection::Up),
                    plot,
                    Some(&x_axis),
                ));
                items.extend(self.bubbles(chart, bubble, (axis, &x_axis), (plot, frame))?);
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.bubble_data_labels(chart, bubble, (axis, &x_axis), (plot, frame))
                });
                Some((items, data_labels))
            }
            _ => Some((Vec::new(), None)),
        }
    }

    fn secondary_gridlines(
        &self,
        chart: &Columns,
        secondary: Option<&ValueAxis>,
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) else {
            return Vec::new();
        };
        let Some(look) = &sec.gridlines else {
            return Vec::new();
        };
        self.axis_gridlines(look, false, (sec_axis, BarDirection::Up), plot)
    }

    fn combo_group_and_axes(
        &mut self,
        chart: &Columns,
        (gap, overlap, bar_count, second): (i64, i64, usize, &crate::chart::ComboSecond),
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        (plot, frame, axis_line): (Edges<Length>, Edges<Length>, Vec<Item>),
    ) -> Option<(Vec<Item>, Option<Vec<Item>>)> {
        let (bar_axis, second_axis) = combo_axes(chart, (axis, secondary));
        let bar_crossing = self.place(bar_axis, (plot.bottom, plot.top), bar_axis.crossing)?;
        let up = (bar_axis, BarDirection::Up);
        let mut items = Vec::new();
        match second {
            crate::chart::ComboSecond::Lines { looks, extras, .. } => {
                let line_axis = second_axis;
                let line_crossing =
                    self.place(line_axis, (plot.bottom, plot.top), line_axis.crossing)?;
                items.extend(self.bars(chart, (gap, overlap), up, (plot, bar_crossing)));
                items.extend(self.bar_error_bars(chart, (gap, overlap), up, plot));
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    let mut all = self.data_labels(chart, (gap, overlap), up, (plot, frame))?;
                    all.extend(self.line_data_labels(
                        chart,
                        looks,
                        (line_axis, None),
                        (plot, frame),
                    )?);
                    Some(all)
                });
                let mut lines = self.line_error_bars(chart, (line_axis, None, across), plot);
                lines.extend(self.series_lines(chart, looks, (line_axis, None, across), plot)?);
                if let Some(extras) = extras.as_deref() {
                    self.append_line_extras(
                        chart,
                        extras,
                        (line_axis, plot, line_crossing),
                        &mut lines,
                    )?;
                }
                self.append_lines_and_axes(
                    chart,
                    (axis, None),
                    plot,
                    (lines, axis_line),
                    &mut items,
                );
                if let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) {
                    items.extend(self.secondary_value_axis(sec, sec_axis, plot));
                }
                Some((items, data_labels))
            }
            crate::chart::ComboSecond::Areas {
                stacking,
                outlines,
                drop_lines,
                ..
            } => {
                let area_axis = second_axis;
                let area_crossing =
                    self.place(area_axis, BarDirection::Up.values(plot), area_axis.crossing)?;
                let cross = chart.category_cross();
                items.extend(self.areas(
                    chart,
                    (area_axis, plot, area_crossing),
                    (bar_count, *stacking, cross, outlines, drop_lines.as_deref()),
                )?);
                items.extend(self.bars(chart, (gap, overlap), up, (plot, bar_crossing)));
                items.extend(self.bar_error_bars(chart, (gap, overlap), up, plot));
                if let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) {
                    items.extend(self.secondary_value_axis(sec, sec_axis, plot));
                }
                items.extend(self.value_axis(chart, (axis, BarDirection::Up), plot));
                items.extend(axis_line);
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    let mut all = self.data_labels(chart, (gap, overlap), up, (plot, frame))?;
                    all.extend(self.area_data_labels(
                        chart,
                        area_axis,
                        (plot, frame),
                        (bar_count, *stacking, cross),
                    )?);
                    Some(all)
                });
                Some((items, data_labels))
            }
        }
    }

    /// Appends `lines` and `axis_line` in target order, followed by the value axis.
    fn append_lines_and_axes(
        &mut self,
        chart: &Columns,
        (axis, x_axis): (&ValueAxis, Option<&ValueAxis>),
        plot: Edges<Length>,
        (lines, axis_line): (Vec<Item>, Vec<Item>),
        items: &mut Vec<Item>,
    ) {
        // quirk: ChartAxisOrder::BeforeLines (src/quirks.rs)
        if decisions::chart_axis_before_lines(&self.context.quirks) {
            items.extend(axis_line);
            items.extend(lines);
            items.extend(self.value_axis_at_x(chart, (axis, BarDirection::Up), plot, x_axis));
        } else {
            items.extend(lines);
            items.extend(self.value_axis_at_x(chart, (axis, BarDirection::Up), plot, x_axis));
            items.extend(axis_line);
        }
    }

    /// What stands across the bottom of the plot area `plot` of a chart in its frame `frame`:
    /// the bands of its categories, or a scatter/bubble chart's x axis ([`Self::x_axis`]),
    /// adjusting `plot.left` and `plot.right` for outer X labels and interior Y labels beside the
    /// value axis `axis`.
    fn axis_across<'a>(
        &mut self,
        chart: &'a Columns,
        (axis, frame): (&ValueAxis, Edges<Length>),
        plot: &mut Edges<Length>,
    ) -> Option<Across<'a>> {
        match &chart.group {
            ChartGroup::Scatter {
                x_values, x_scale, ..
            } => {
                let (x_axis, left, right) =
                    self.x_axis(chart, (x_values, *x_scale, None), (frame, *plot))?;
                let ends = (left, right);
                (plot.left, plot.right) = self.placed_ends(chart, (axis, &x_axis), frame, ends)?;
                Some(Across::Values(x_axis, x_values))
            }
            ChartGroup::Bubble(b) => {
                let (x_axis, left, right) = self.x_axis(
                    chart,
                    (&b.x_values, b.x_scale, Some(b.bubble_scale)),
                    (frame, *plot),
                )?;
                let ends = (left, right);
                (plot.left, plot.right) = self.placed_ends(chart, (axis, &x_axis), frame, ends)?;
                Some(Across::Values(x_axis, &b.x_values))
            }
            ChartGroup::Columns { .. }
            | ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Combo { .. } => Some(Across::Bands),
            // Horizontal bars, 3-D columns, pies, doughnuts, of-pies, and radars have their own layouts.
            ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Scene3D(_)
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. }
            | ChartGroup::OfPie(_)
            | ChartGroup::Radar(_) => None,
        }
    }

    /// The plot area of Word's default chart in Calibri: it ends [`CHART_PLOT_RIGHT`] left of
    /// the frame's right edge, starts after the widest value label, below the title, and
    /// above the category labels and the legend. `None` for a deleted value axis or low
    /// category labels, which only the plot area of the font's lines places.
    fn default_plot(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if chart.axis_forms != AxisForms::default() {
            return None;
        }
        let title = chart.title.as_ref().filter(|title| !title.overlay)?;
        let size = chart.label_size;
        let value_size = chart.value_label_size;
        let widths = self.label_widths(axis, value_label_look(chart)?)?;
        let widest = widths.into_iter().max()?;
        let left = frame.left
            + CHART_VALUE_LABEL_LEFT
            + widest
            + value_size
                .checked_mul(CHART_VALUE_LABEL_GAP)?
                .div_toward_zero(THOUSANDTHS);
        let right = frame.right - CHART_PLOT_RIGHT;
        let title_height = self.title_block_height(title, &chart.font, frame)?;
        let below_title = CHART_TITLE_TOP + title_height;
        let below_label = CHART_TITLE_LABEL_TOP
            + self
                .chart_line(chart, chart.value_label_size)?
                .div_toward_zero(2);
        let top = frame.top + below_title.max(below_label);
        let bottom = frame.bottom
            - (CHART_BOTTOM
                + size
                    .checked_mul(CHART_BOTTOM_PER_SIZE)?
                    .div_toward_zero(THOUSANDTHS));
        Some(Edges {
            left,
            top,
            right,
            bottom,
        })
    }

    /// The primary value axis, the secondary right value axis if any, and the plot area of a
    /// chart whose plot area comes from its labels' lines: the axes of at most
    /// [`CHART_AXIS_STEPS`] units and their plot area, with fewer units where the plot area's
    /// height does not hold them ([`Self::roomed_axis`]).
    fn font_line_axes_and_plot(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(ValueAxis, Option<ValueAxis>, Edges<Length>)> {
        let axis = ValueAxis::of(chart)?;
        let secondary = match chart.secondary_axis.as_deref() {
            Some(sec) => Some(ValueAxis::for_secondary(chart, sec, CHART_AXIS_STEPS)?),
            None => None,
        };
        let plot = self.font_line_plot_with(chart, (&axis, secondary.as_ref()), frame)?;
        self.roomed_axis(chart, (axis, secondary, plot), frame)
    }

    /// From `fitted`, the axes of at most [`CHART_AXIS_STEPS`] units and their plot area: on a
    /// target whose variant is `ChartAxisRoom::LabelLines`, each automatic axis takes at most as
    /// many units as [`room_units`] gives for its labels' single line and the height of the plot
    /// area whose category labels below take one upright line ([`BelowLines::One`]), since the
    /// target picks the unit before it wraps or turns those labels, and in which every label
    /// takes the value labels' lines ([`Self::unit_side_lines`]). A deleted value axis, which
    /// has no labels, takes at most as many as [`spare_room_units`] gives for the chart text's
    /// single line and the height of the plot area without category labels below it
    /// ([`BelowLines::Absent`]). The plot area is laid out again when a unit changes, because
    /// the new labels' widths move its left edge.
    fn roomed_axis(
        &mut self,
        chart: &Columns,
        fitted: (ValueAxis, Option<ValueAxis>, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<(ValueAxis, Option<ValueAxis>, Edges<Length>)> {
        let context = self.context;
        decisions::chart_axis_room(&context.quirks, fitted, |fitted| {
            let (mut axis, mut secondary, mut plot) = fitted;
            let height = self.counted_height(chart, (&axis, secondary.as_ref()), frame)?;
            let mut changed = false;
            let most = self.primary_room(chart, (&axis, secondary.as_ref()), frame, height)?;
            if axis.steps > most {
                axis = ValueAxis::with_most(chart, most)?;
                changed = true;
            }
            if let (Some(sec), Some(sec_axis)) =
                (chart.secondary_axis.as_deref(), secondary.as_ref())
            {
                let sec_line = self.line_of(&styled_props(&sec.font, sec.label_size, sec.style))?;
                let sec_most = room_units(height, sec_line);
                if sec_axis.steps > sec_most {
                    secondary = Some(ValueAxis::for_secondary(chart, sec, sec_most)?);
                    changed = true;
                }
            }
            if changed {
                plot = self.font_line_plot_with(chart, (&axis, secondary.as_ref()), frame)?;
            }
            Some((axis, secondary, plot))
        })
    }

    /// The height in which the target counts the units of the value axes of `chart` in `frame`:
    /// that of the plot area of one line of category labels, with the room of the title below
    /// the category axis that the count leaves out ([`Self::uncounted_title_room`]).
    fn counted_height(
        &mut self,
        chart: &Columns,
        axes: (&ValueAxis, Option<&ValueAxis>),
        frame: Edges<Length>,
    ) -> Option<Length> {
        let one_line = self.font_line_plot_in(chart, axes, frame, BelowLines::One)?;
        Some(one_line.bottom - one_line.top + self.uncounted_title_room(chart, frame)?)
    }

    /// The most major units of the primary value axis `axis` in `frame` ([`Self::roomed_axis`]):
    /// [`room_units`] of its labels' single line in the plot area of one line of category
    /// labels, `height` high, or for a deleted value axis [`spare_room_units`] of the chart
    /// text's single line in the plot area without category labels below it.
    fn primary_room(
        &mut self,
        chart: &Columns,
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
        frame: Edges<Length>,
        height: Length,
    ) -> Option<i64> {
        if chart.axis_forms.value_labels != ValueLabels::Deleted {
            return Some(room_units(
                height,
                self.chart_line(chart, chart.value_label_size)?,
            ));
        }
        let bare = self.font_line_plot_in(chart, (axis, secondary), frame, BelowLines::Absent)?;
        let text = styled_props(
            &chart.text_font,
            chart.text_size,
            crate::chart::AxisTextStyle::default(),
        );
        Some(spare_room_units(
            bare.bottom - bare.top,
            self.line_of(&text)?,
        ))
    }

    /// The anchor plot box passed to `chart_legend`: `plot`, with `right` restored past any
    /// secondary right value-axis label room so a right legend stands to the right of the
    /// secondary labels at its normal non-secondary anchor.
    fn legend_plot_for(
        &mut self,
        chart: &Columns,
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
        mut plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if chart.plot_place != PlotPlace::Automatic
            && chart.legend_reserves_room()
            && matches!(
                chart.legend,
                Some(LegendPlace::Right | LegendPlace::TopRight)
            )
        {
            let legend = self.legend_lines(chart)?;
            plot.right = frame.right - CHART_PLOT_RIGHT - self.side_legend(chart, legend, frame)?;
            return Some(plot);
        }
        if let RightLabels::Shown(right_room) = self.right_labels_room(chart, secondary)? {
            plot.right = plot.right + right_room + CHART_LINES_LABEL_START - CHART_PLOT_RIGHT;
        } else if vertical_value_label_side(chart) == ValueLabelSide::RightEdge
            && !chart.axis_forms.value_labels.absent()
        {
            let widest = self.widest_label(chart, axis)?;
            let gap = self.value_lines(chart)?.label_gap()?;
            plot.right = plot.right + widest + gap + CHART_LINES_LABEL_START - CHART_PLOT_RIGHT;
        }
        plot.right += self.secondary_axis_title_room(chart, frame)?;
        Some(plot)
    }

    /// The width of the secondary right value axis' widest label plus its gap, or
    /// [`RightLabels::Absent`] when `chart` has no shown secondary right value labels.
    fn right_labels_room(
        &mut self,
        chart: &Columns,
        secondary: Option<&ValueAxis>,
    ) -> Option<RightLabels> {
        let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) else {
            return Some(RightLabels::Absent);
        };
        if sec.labels_hidden {
            return Some(RightLabels::Absent);
        }
        let sec_lines = self.lines_of(&styled_props(&sec.font, sec.label_size, sec.style))?;
        let widest = self.end_label_width(
            sec_axis,
            (&sec.format, &sec.font, sec.label_size, sec.style),
        )?;
        Some(RightLabels::Shown(widest + sec_lines.label_gap()?))
    }

    #[cfg(test)]
    fn font_line_plot(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        self.font_line_plot_with(chart, (axis, None), frame)
    }

    fn font_line_plot_with(
        &mut self,
        chart: &Columns,
        axes: (&ValueAxis, Option<&ValueAxis>),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        self.font_line_plot_in(chart, axes, frame, BelowLines::Drawn)
    }

    /// The plot area of [`Self::font_line_plot_with`] whose category labels below take the room
    /// that `below` gives.
    fn font_line_plot_in(
        &mut self,
        chart: &Columns,
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
        frame: Edges<Length>,
        below: BelowLines,
    ) -> Option<Edges<Length>> {
        let (left_widest, right_room) = self.side_label_rooms(chart, (axis, secondary))?;
        let labels_above = below != BelowLines::Absent && category_labels_above(chart, axis);
        let labels_below = below != BelowLines::Absent
            && !chart.axis_forms.category_hidden
            && !labels_above
            && (below == BelowLines::One
                || axis.crossing_at_start()
                || chart.axis_forms.low_labels);
        let mut plot = self.label_plot(
            chart,
            (left_widest, right_room),
            (labels_below, below),
            frame,
        )?;
        self.move_category_title(chart, (axis, labels_below), frame, &mut plot)?;
        if labels_above {
            self.apply_top_category_room(chart, right_room.is_some(), frame, &mut plot)?;
        } else if below == BelowLines::Drawn && !labels_below && hangs_inside(chart) {
            let full = self.label_plot(chart, (left_widest, right_room), (true, below), frame)?;
            let lines = self.label_lines(chart)?;
            let edge = self.plot_side_lines(chart, lines)?.untitled_edge();
            plot.bottom = bottom_for_inner_labels(axis, plot, (full.bottom, edge), frame)?;
        } else if below == BelowLines::Drawn && !labels_below {
            return self.moved_manual_plot(chart, axis, plot, frame);
        }
        Some(plot)
    }

    /// The plot area `plot` of an `inner` manual layout in `frame`, moved for category labels turned
    /// 45 degrees that hang from the category axis inside it, on a target that moves it
    /// ([`decisions::chart_manual_plot_moves`]). With the part `r` of the plot area below the
    /// axis and `h` its height, the labels as they are cut for the plot area
    /// ([`Self::below_form_at`]) hang `o = room - r × h` below it, and its bottom lies at least
    /// `o / (1 - r)` above the frame's bottom. Where the file puts it lower, the plot area moves up
    /// with its height, but its top at most to half a line of the value labels below the frame's.
    /// Its new top stays, and the bottom goes where the whole labels
    /// ([`Self::whole_diagonal_form`]) end at the frame's bottom ([`bottom_for_inner_labels`], with
    /// half a line of the value labels as the pad), but at most to that half line above it.
    /// Reversed categories, for which Word moves the left and the right edge too, keep the written
    /// place.
    fn moved_manual_plot(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let manual = matches!(chart.plot_place, PlotPlace::Manual(layout) if layout.inner);
        if !manual
            || !hangs_in_flat_chart(chart)
            || chart.axis_forms.is_reversed()
            || !decisions::chart_manual_plot_moves(&self.context.quirks)
        {
            return Some(plot);
        }
        let (height, span) = (plot.bottom - plot.top, plot.right - plot.left);
        let anchor = axis.along((plot.bottom, plot.top), axis.crossing)?;
        let (depth, above) = (plot.bottom - anchor, anchor - plot.top);
        let cut = self.below_form_at(chart, span, frame, Some(anchor));
        let Some(cut) = cut.and_then(|cut| self.diagonal_room(chart, &cut)) else {
            return Some(plot);
        };
        if above <= Length::ZERO || depth <= Length::ZERO {
            return Some(plot);
        }
        let beyond = (cut - depth)
            .checked_mul(height.units())?
            .checked_div_round(above.units())?;
        let up = plot.bottom - (frame.bottom - beyond);
        if up <= Length::ZERO {
            return Some(plot);
        }
        let lines = self.label_lines(chart)?;
        let half_line = self.plot_side_lines(chart, lines)?.left_half_line();
        let edge = CHART_LINES_UNTITLED_LABEL_TOP + half_line;
        let top = (plot.top - up).max(frame.top + half_line);
        let Some((whole, _)) = self.whole_diagonal_form(chart, (top, span), frame) else {
            return Some(plot);
        };
        let whole = frame.bottom - self.diagonal_room(chart, &whole)?;
        let lowest = Edges {
            top,
            bottom: frame.bottom - half_line,
            ..plot
        };
        let bottom = bottom_for_inner_labels(axis, lowest, (whole, edge), frame)?;
        let moved = Edges { bottom, ..lowest };
        Some(moved)
    }

    /// Moves the room of the category axis' title in the automatic plot area `plot` from below it
    /// to above it for an axis whose title stands there ([`axis_title::category_title_above`]), and
    /// with it the bottom edge of a plot area without a title or labels below, `labels_below`.
    fn move_category_title(
        &mut self,
        chart: &Columns,
        (axis, labels_below): (&ValueAxis, bool),
        frame: Edges<Length>,
        plot: &mut Edges<Length>,
    ) -> Option<()> {
        if chart.plot_place == PlotPlace::Automatic && axis_title::category_title_above(chart, axis)
        {
            let (_, below) = self.axis_title_rooms(chart, frame)?;
            plot.bottom += below;
            if !labels_below && titled_below_inner_labels(chart) {
                let lines = self.label_lines(chart)?;
                let edge = self.plot_side_lines(chart, lines)?.untitled_edge();
                plot.bottom -= edge - CHART_LINES_UNTITLED_LABEL_TOP;
            }
            plot.top += self.above_axis_title_room(chart, frame)?;
        }
        Some(())
    }

    /// How far a chart title and a legend at the top of `chart` push down what stands below them in
    /// `frame`.
    pub(super) fn top_beyond_axis_title(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        let title = self.title_room(chart, sides, frame)? - sides.untitled_edge();
        if chart.legend_reserves_room() && chart.legend == Some(LegendPlace::Top) {
            let legend = self.legend_lines(chart)?;
            return Some(title + self.horizontal_legend_room(chart, legend, frame)?);
        }
        Some(title)
    }

    fn side_label_rooms(
        &mut self,
        chart: &Columns,
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
    ) -> Option<(Option<Length>, Option<Length>)> {
        let widest = if chart.axis_forms.value_labels.absent() {
            None
        } else {
            Some(self.widest_label(chart, axis)?)
        };
        let sec_room = match self.right_labels_room(chart, secondary)? {
            RightLabels::Absent => None,
            RightLabels::Shown(room) => Some(room),
        };
        let pair = match vertical_value_label_side(chart) {
            ValueLabelSide::RightEdge => {
                let room = match widest {
                    Some(w) => Some(w + self.value_lines(chart)?.label_gap()?),
                    None => sec_room,
                };
                (None, room)
            }
            ValueLabelSide::Interior => (None, sec_room),
            ValueLabelSide::LeftEdge => (widest, sec_room),
        };
        Some(pair)
    }

    fn apply_top_category_room(
        &mut self,
        chart: &Columns,
        has_right_axis: bool,
        frame: Edges<Length>,
        plot: &mut Edges<Length>,
    ) -> Option<()> {
        if matches!(chart.plot_place, PlotPlace::Manual(layout) if layout.inner) {
            return Some(());
        }
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        plot.top += self.below_base(chart)? - (lines.legend_room()? + sides.untitled_edge());
        let layout = self.below_form(chart, plot.right - plot.left, frame);
        let (left, right) = self.below_horizontal_edges(
            chart,
            (plot.left, plot.right, has_right_axis),
            frame,
            (layout.as_ref(), sides.below),
        );
        plot.left = left;
        plot.right = right;
        Some(())
    }

    /// The plot area of [`Self::font_line_axes_and_plot`] whose labels at the left are `widest` wide at
    /// most, or that has no labels at the left when `widest` is `None`, with a band of labels
    /// below it when `labels_below`. Each side's labels take their own lines
    /// ([`Self::plot_side_lines`]): the gap, the half line at the top and the untitled edges
    /// come from the labels at the left, the band and the part of the top at the bottom from
    /// the labels below, and the legend's line and room from the category labels', the
    /// legend's size. In the plot area of the unit ([`BelowLines::One`]) the value labels' lines
    /// stand at the left and below ([`Self::unit_side_lines`]). `None` for
    /// a plot area without labels at the left in the outer box of a manual layout, which these
    /// rules do not place.
    fn label_plot(
        &mut self,
        chart: &Columns,
        (widest, right_room): (Option<Length>, Option<Length>),
        (labels_below, below): (bool, BelowLines),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let lines = self.label_lines(chart)?;
        let sides = self.side_lines_of(chart, lines, below)?;
        let labels = match widest {
            Some(widest) => Some(widest + sides.left_gap()?),
            None => None,
        };
        // The unit of a value axis comes from the automatic plot area of the frame, also where
        // the plot area has a manual inner box.
        if let PlotPlace::Manual(layout) = chart.plot_place
            && (below == BelowLines::Drawn || !layout.inner)
        {
            let left_labels = labels;
            let labels = left_labels.or_else(|| layout.inner.then_some(Length::ZERO))?;
            let plot = self.manual_plot(chart, layout, frame, (labels, labels_below), sides)?;
            return self.clamp_manual_inner(
                chart,
                layout.inner,
                plot,
                (left_labels, right_room, labels_below, sides),
                frame,
            );
        }
        let title_room = self.title_room(chart, sides, frame)?;
        let (value_title, category_title) = self.axis_title_rooms(chart, frame)?;
        let right_title = self.secondary_axis_title_room(chart, frame)?;
        let left = labels.map_or(frame.left + CHART_PLOT_RIGHT, |labels| {
            frame.left + CHART_LINES_LABEL_START + labels
        }) + value_title;
        let right = right_room.map_or(frame.right - CHART_PLOT_RIGHT, |room| {
            frame.right - CHART_LINES_LABEL_START - room
        }) - right_title;
        let (left, right, bottom_room) = self.plot_below_room(
            chart,
            (left, right, right_room.is_some()),
            (lines, sides),
            (labels_below, below),
            frame,
        )?;
        let plot = Edges {
            left,
            top: frame.top + title_room,
            right,
            bottom: frame.bottom - bottom_room - category_title,
        };
        self.with_legend(chart, lines, plot, frame)
    }

    /// Clamps a manual `inner` plot box inside `frame` so left/right value labels, a data-table
    /// stub, top value labels, and bottom category labels do not cross the chart frame boundary.
    /// Shifts the box first to preserve its manual width and height, shrinking a side only when
    /// the clamped bounds leave less room than the requested span.
    fn clamp_manual_inner(
        &mut self,
        chart: &Columns,
        inner: bool,
        plot: Edges<Length>,
        (left_labels, right_room, labels_below, sides): (
            Option<Length>,
            Option<Length>,
            bool,
            SideLines,
        ),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if !inner {
            return Some(plot);
        }
        let mut min_left =
            left_labels.map_or(frame.left, |w| frame.left + CHART_LINES_OUTER_GAP + w);
        if let Some(table) = chart.data_table.as_deref() {
            let metrics = self.data_table_metrics(chart, table, None)?;
            min_left = min_left.max(frame.left + CHART_DATA_TABLE_MANUAL_LEFT + metrics.stub_width);
        }
        let max_right = right_room.map_or(frame.right, |room| {
            frame.right - CHART_LINES_OUTER_GAP - room
        });
        let min_top = if left_labels.is_some() {
            frame.top + sides.left_half_line()
        } else {
            frame.top
        };
        let max_bottom = if labels_below && chart.data_table.is_none() {
            frame.bottom - (CHART_LINES_OUTER_GAP + sides.below.band() + sides.below.top_part())
        } else {
            frame.bottom
        };
        let (left, right) = clamp_span((plot.left, plot.right), (min_left, max_right))?;
        let (top, bottom) = clamp_span((plot.top, plot.bottom), (min_top, max_bottom))?;
        Some(Edges {
            left,
            top,
            right,
            bottom,
        })
    }

    /// Computes `(plot_left, plot_right, bottom_room)` below the plot area for a data table,
    /// category labels, or bare bottom edge.
    fn plot_below_room(
        &mut self,
        chart: &Columns,
        (left, right, has_right_axis): (Length, Length, bool),
        (lines, sides): (LabelLines, SideLines),
        (labels_below, room_of): (bool, BelowLines),
        frame: Edges<Length>,
    ) -> Option<(Length, Length, Length)> {
        if let Some(table) = chart.data_table.as_deref() {
            let base = self.data_table_metrics(chart, table, None)?;
            let plot_left = left.max(frame.left + CHART_DATA_TABLE_LEFT + base.stub_width);
            let metrics = if chart.group.is_3d() {
                base
            } else {
                self.data_table_metrics(chart, table, Some((plot_left, right)))?
            };
            return Some((
                plot_left,
                right,
                lines.legend_room()? + metrics.total_height + CHART_DATA_TABLE_BOTTOM,
            ));
        }
        if labels_below {
            self.below_room(
                chart,
                (left, right, has_right_axis),
                frame,
                (sides.below, room_of),
            )
        } else {
            let edge = if titled_below_inner_labels(chart) {
                CHART_LINES_UNTITLED_LABEL_TOP
            } else {
                sides.untitled_edge()
            };
            Some((left, right, lines.legend_room()? + edge))
        }
    }

    /// The plot area's left edge, right edge, and distance from the frame's bottom with category
    /// labels below it in `frame`, from the edges `left` and `right` of [`Self::label_plot`] and
    /// the lines of the labels below (`below`): the left edge moves right to
    /// [`CHART_TURNED_LABEL_LEFT`] beyond the reach of labels turned 45 degrees
    /// ([`categories::CategoryLayout::left_reach`] with the span from the frame's left edge) when
    /// that lies further right; without a secondary right value axis, the right edge moves left
    /// by any right overhang of skipped category labels ([`categories::CategoryLayout::right_overhang`]);
    /// and the distance is [`Self::below_base`] and the labels' room beyond one line
    /// ([`categories::CategoryLayout::room`] of [`Self::below_form`]), which
    /// [`BelowLines::One`] leaves out with the labels' written distance
    /// ([`Self::label_offset_shift`]).
    fn below_room(
        &mut self,
        chart: &Columns,
        (left, right, has_right_axis): (Length, Length, bool),
        frame: Edges<Length>,
        (below, room_of): (LabelLines, BelowLines),
    ) -> Option<(Length, Length, Length)> {
        let layout = self.below_form(chart, right - left, frame);
        let inner_room = match (&layout, room_of) {
            (Some(layout), BelowLines::Drawn) => layout.room(below)?,
            (None, _) | (_, BelowLines::One | BelowLines::Absent) => Length::ZERO,
        };
        let room = categories::multi_level_bottom_extra(chart, inner_room, below)?;
        let (left, right) = self.below_horizontal_edges(
            chart,
            (left, right, has_right_axis),
            frame,
            (layout.as_ref(), below),
        );
        // The target picks a value axis' unit before it counts the labels' distance.
        let uncounted = match room_of {
            BelowLines::One => self.label_offset_shift(chart)?,
            BelowLines::Drawn | BelowLines::Absent => Length::ZERO,
        };
        let base = self.below_base_of(chart, below)? - uncounted;
        Some((left, right, base + room))
    }

    /// Adjusts automatic `(plot_left, plot_right)` for category label overhang below the plot:
    /// 45-degree left reach, `midCat` left/right label half-width overhangs, and skipped-label
    /// right overhang.
    fn below_horizontal_edges(
        &mut self,
        chart: &Columns,
        (left, right, has_right_axis): (Length, Length, bool),
        frame: Edges<Length>,
        (layout, below): (Option<&categories::CategoryLayout>, LabelLines),
    ) -> (Length, Length) {
        let cross = chart.category_cross();
        let reversed = chart.axis_forms.is_reversed();
        let cat_count = chart.category_names.as_ref().map_or(0, Vec::len);
        let reach = layout.and_then(|layout| layout.left_reach(right - frame.left, cross));
        let mut left = reach.map_or(left, |reach| {
            left.max(frame.left + CHART_TURNED_LABEL_LEFT + reach)
        });
        if cross.left_mid(reversed) && cat_count > 0 {
            let left_idx = if reversed { cat_count - 1 } else { 0 };
            let overhang = self
                .mid_cat_edge_overhang(chart, layout, below, left_idx, false)
                .unwrap_or(Length::ZERO);
            left = left.max(frame.left + CHART_PLOT_RIGHT + overhang);
        }
        let right_shrink = if has_right_axis {
            Length::ZERO
        } else if cross.right_mid(reversed) && cat_count > 0 {
            let right_idx = if reversed { 0 } else { cat_count - 1 };
            self.mid_cat_edge_overhang(chart, layout, below, right_idx, true)
                .unwrap_or(Length::ZERO)
        } else {
            let count = i64::try_from(cat_count).unwrap_or(1).max(1);
            let share = (right - frame.left).div_toward_zero(count);
            layout
                .and_then(|layout| layout.right_overhang(share, below, reversed))
                .unwrap_or(Length::ZERO)
        };
        (left, right - right_shrink)
    }

    /// The distance from the plot area's bottom to the frame's bottom with one upright line of
    /// category labels and the legend below it: [`CHART_LINES_BOTTOM`], a band and a part of
    /// the top of the labels below, and the room of a legend in the category labels' lines
    /// ([`LabelLines::legend_room`]), which [`Self::legend_bottom`] takes back.
    fn below_base(&mut self, chart: &Columns) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        self.below_base_of(chart, sides.below)
    }

    /// How much farther below the plot area the category labels of `chart` start than
    /// [`LabelLines::category_start`], for the distance that the axis writes (`c:lblOffset`): one
    /// part in [`CHART_LABEL_OFFSET_PARTS`] of the win line of the labels' face, and at least
    /// [`CHART_LABEL_OFFSET_LEAST`], for each 100 beyond the default of 100, and as much nearer
    /// below it.
    fn label_offset_shift(&mut self, chart: &Columns) -> Option<Length> {
        let beyond = chart.axis_forms.category_label_offset.unwrap_or(PERCENT) - PERCENT;
        if beyond == 0 || chart.group.is_horizontal_bars() {
            return Some(Length::ZERO);
        }
        let step = (self.label_lines(chart)?.line)
            .div_toward_zero(CHART_LABEL_OFFSET_PARTS)
            .max(CHART_LABEL_OFFSET_LEAST);
        Some(step.checked_mul(beyond)?.div_toward_zero(PERCENT))
    }

    /// [`Self::below_base`] with the band and the part of the top of the lines `below`.
    fn below_base_of(&mut self, chart: &Columns, below: LabelLines) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let offset = self.label_offset_shift(chart)?;
        Some(CHART_LINES_BOTTOM + below.band() + below.top_part() + offset + lines.legend_room()?)
    }

    /// The height of `frame` of which the turned line box of labels turned 45 degrees below an
    /// automatic plot area takes at most half: the frame's height less the plot area's distance
    /// from the frame's top before any labels ([`Self::title_room`], and the room of a legend at
    /// the top or the top right), less as much at the bottom as that distance without a title
    /// ([`LabelLines::untitled_edge`] of the labels at the left), and less the rooms of a
    /// legend at the bottom (or the bottom pad of one at the top right) and of the category
    /// axis' title.
    fn diagonal_label_height(&mut self, chart: &Columns, frame: Edges<Length>) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        let mut top = self.title_room(chart, sides, frame)?;
        let (_, category_title) = self.axis_title_rooms(chart, frame)?;
        let mut bottom = sides.untitled_edge() + category_title;
        if let Some(place) = chart.legend.filter(|_| chart.legend_reserves_room()) {
            let legend = self.legend_lines(chart)?;
            match place {
                LegendPlace::Top => top += self.horizontal_legend_room(chart, legend, frame)?,
                LegendPlace::Bottom => {
                    bottom += self.horizontal_legend_room(chart, legend, frame)?;
                }
                LegendPlace::TopRight => {
                    let (top_room, bottom_pad) =
                        self.top_right_legend_room(chart, legend, frame)?;
                    top += top_room;
                    bottom += bottom_pad;
                }
                LegendPlace::Left | LegendPlace::Right => {}
            }
        }
        Some(frame.bottom - frame.top - top - bottom)
    }

    /// The distance of the plot area's top from the frame's top, from the lines `sides` of the
    /// labels: below the title's lines and [`CHART_TITLE_TOP`], or
    /// [`CHART_LINES_TITLE_LABEL_TOP`] and half a line of the labels at the left when that is
    /// more, or without a title [`SideLines::untitled_edge`]. Without labels at the left the top
    /// takes no half line.
    fn title_room(
        &mut self,
        chart: &Columns,
        sides: SideLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let Some(title) = chart.title.as_ref().filter(|title| !title.overlay) else {
            return Some(sides.untitled_edge());
        };
        let half_line = sides.value_half_line();
        let title_height = self.title_block_height(title, &chart.font, frame)?;
        Some(title_height + CHART_TITLE_TOP.max(CHART_LINES_TITLE_LABEL_TOP + half_line))
    }

    /// The plot area of a chart whose legend stands at its place, from `plot`, the plot area
    /// with the legend at the bottom, whose room comes from the labels' lines `lines`. The
    /// legend's own lines ([`Self::legend_lines`]) give the room on its side: a legend at the
    /// bottom moves the bottom by the difference of their [`LabelLines::legend_room`], and a
    /// chart without a legend at the bottom moves the bottom down by the labels' room
    /// ([`Self::legend_bottom`]); a legend at the top moves the top down by its room, and a
    /// legend at the left or the right takes [`Self::side_legend`] from that side.
    fn with_legend(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        mut plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        plot.bottom -= self.legend_bottom(chart, lines, frame)?;
        if !chart.legend_reserves_room() {
            return Some(plot);
        }
        let legend = match chart.legend {
            Some(_) => self.legend_lines(chart)?,
            None => lines,
        };
        match chart.legend {
            Some(LegendPlace::Top) => {
                plot.top += self.horizontal_legend_room(chart, legend, frame)?;
            }
            Some(LegendPlace::Left) => plot.left += self.side_legend(chart, legend, frame)?,
            Some(LegendPlace::Right) => plot.right -= self.side_legend(chart, legend, frame)?,
            Some(LegendPlace::TopRight) => {
                let (top_room, bottom_pad) = self.top_right_legend_room(chart, legend, frame)?;
                plot.right -= self.side_legend(chart, legend, frame)?;
                plot.top += top_room;
                plot.bottom -= bottom_pad;
            }
            Some(LegendPlace::Bottom) | None => {}
        }
        Some(plot)
    }

    /// How much farther the plot area's bottom lies from the frame's bottom than the room
    /// that [`Self::label_plot`] gives it, whose legend's room is that of the labels' lines
    /// `lines`: a legend at the bottom's own room less that room, or less that room for a
    /// legend at another place, an overlaid legend, or no legend.
    fn legend_bottom(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let room = lines.legend_room()?;
        if chart.legend_reserves_room() && chart.legend == Some(LegendPlace::Bottom) {
            let legend = self.legend_lines(chart)?;
            Some(self.horizontal_legend_room(chart, legend, frame)? - room)
        } else {
            Some(Length::ZERO - room)
        }
    }

    /// The vertical room taken from the plot area by a bottom or top legend in `frame`: one
    /// [`LabelLines::legend_room`] when all entries fit on one row (or under a manual legend box),
    /// or `legend_room + (rows - 1) * row_step - CHART_LEGEND_MULTI_ROW_TRIM` when automatic
    /// wrapping puts the entries onto `rows >= 2` rows.
    fn horizontal_legend_room(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let single = lines.legend_room()?;
        if chart.legend_box != crate::chart::LegendBox::Automatic
            || chart.legend_text.unsupported_entries
            || !matches!(chart.legend, Some(LegendPlace::Bottom | LegendPlace::Top))
        {
            return Some(single);
        }
        let Some(rows) = self.horizontal_legend_row_count(chart, lines, frame) else {
            return Some(single);
        };
        if rows == 0 {
            return Some(CHART_LINES_LEGEND_PAD);
        }
        if rows <= 1 {
            return Some(single);
        }
        let step = legend::row_step(lines)?;
        let extra = step.checked_mul(i64::try_from(rows - 1).ok()?)?;
        Some(single + extra - crate::params::CHART_LEGEND_MULTI_ROW_TRIM)
    }

    /// The width that a legend at the left or the right takes from the plot area in `frame`: the
    /// widest line of its entries' names, broken as the legend at its automatic place breaks them
    /// ([`Self::side_names`]), also when the legend has a box of its own,
    /// [`CHART_LINES_LEGEND_PAD`] and what its keys add ([`legend::Keys::side_room`]:
    /// [`crate::params::CHART_LINES_SIDE_LEGEND`] of the legend's line `lines`, or a line
    /// key's area), and at most the widest legend ([`CHART_SIDE_LEGEND_WIDEST`]) and
    /// [`CHART_SIDE_LEGEND_BESIDE`].
    fn side_legend(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let widest = self.side_names(chart, lines, frame)?.widest;
        let most = (frame.right - frame.left).div_toward_zero(CHART_SIDE_LEGEND_WIDEST)
            + CHART_SIDE_LEGEND_BESIDE;
        let room = widest + CHART_LINES_LEGEND_PAD + legend::Keys::of(chart).side_room(lines)?;
        Some(room.min(most))
    }

    /// The width of the left tick labels and their gap, or zero when the left axis draws no
    /// labels.
    pub(super) fn left_labels_room(&mut self, chart: &Columns, axis: &ValueAxis) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        let widest = if chart.group.is_horizontal_bars() {
            if chart.axis_forms.category_hidden {
                None
            } else {
                self.widest_category(chart)
            }
        } else if chart.axis_forms.value_labels.absent() {
            None
        } else {
            self.widest_label(chart, axis)
        };
        match widest {
            Some(widest) => Some(widest + sides.left_gap()?),
            None => Some(Length::ZERO),
        }
    }

    /// The vertical room below `plot.bottom` occupied by the bottom tick labels without any
    /// bottom legend.
    pub(super) fn below_labels_room(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if let Some(table) = chart.data_table.as_deref() {
            let metrics = self.data_table_metrics(chart, table, Some((plot.left, plot.right)))?;
            return Some(metrics.total_height + CHART_DATA_TABLE_BOTTOM);
        }
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        let labels_below = if chart.group.is_horizontal_bars() {
            !chart.axis_forms.value_labels.absent()
        } else {
            !chart.axis_forms.category_hidden
                && !category_labels_above(chart, axis)
                && (axis.crossing_at_start() || chart.axis_forms.low_labels)
        };
        if labels_below {
            let (_, _, room) = self.below_room(
                chart,
                (plot.left, plot.right, false),
                frame,
                (sides.below, BelowLines::Drawn),
            )?;
            Some(room - lines.legend_room()?)
        } else if chart.group.is_horizontal_bars() && chart.axis_forms.value_labels.absent() {
            Some(Length::ZERO)
        } else {
            Some(sides.untitled_edge())
        }
    }

    /// The width that the value labels of `chart` take beside a plot area of
    /// `ChartPlotArea::FontLines` ([`Self::end_label_width`]), or `None` when the target does not
    /// write a label in the chart's label format.
    fn widest_label(&mut self, chart: &Columns, axis: &ValueAxis) -> Option<Length> {
        self.end_label_width(axis, value_label_look(chart)?)
    }

    /// The width of the widest of the labels at the ends of `axis` ([`CHART_ROOM_END_LABELS`]) in
    /// the look `look`.
    fn end_label_width(&mut self, axis: &ValueAxis, look: ValueLabelLook<'_>) -> Option<Length> {
        let widths = self.label_widths(axis, look)?;
        let last = widths.iter().rev().take(CHART_ROOM_END_LABELS);
        let ends = widths.iter().take(CHART_ROOM_END_LABELS).chain(last);
        ends.max().copied()
    }

    /// The width of each label of `axis`, from the lowest, in the look `look`.
    fn label_widths(
        &mut self,
        axis: &ValueAxis,
        (format, font, size, style): ValueLabelLook<'_>,
    ) -> Option<Vec<Length>> {
        let props = styled_props(font, size, style);
        axis.labels()
            .map(|value| Some(self.written_width(&props, &format.write(value)?)))
            .collect()
    }

    /// The room of the written label `written` in the look `props`: its text pieces together
    /// as [`Self::text_width`] measures them, a piece in Persian digits by the glyphs that draw it
    /// ([`Self::number_text`]), and each blank as wide as a space.
    fn written_width(&mut self, props: &RunProps, written: &WrittenLabel) -> Length {
        let mut text = String::new();
        let mut others = Length::ZERO;
        for piece in &written.pieces {
            match piece {
                LabelPiece::Text(own) if own.chars().any(order::is_persian_digit) => {
                    others += self
                        .number_text(props, own)
                        .map_or(Length::ZERO, |shaped| shaped.width());
                }
                LabelPiece::Text(own) => text.push_str(own),
                LabelPiece::Blank(_) => others += self.text_width(props, " "),
            }
        }
        self.text_width(props, &text) + others
    }

    /// Where `value` lies on the value axis `axis` drawn from `from` to `to`
    /// ([`ValueAxis::along`]), as the axis' gridlines and its crossing and a scatter chart's
    /// points lie: at the axis' end for its lowest and highest values, and centered on the
    /// layout device between them.
    fn place(
        &self,
        axis: &ValueAxis,
        (from, to): (Length, Length),
        value: Decimal,
    ) -> Option<Length> {
        let exact = axis.along((from, to), value)?;
        Some(if value == axis.low || value == axis.high {
            exact
        } else {
            self.device.snap(exact)
        })
    }

    /// Where `value` lies along `(from, to)` on `axis` on the layout device, without clamping to
    /// `[axis.low, axis.high]`.
    fn place_unclamped(
        &self,
        axis: &ValueAxis,
        (from, to): (Length, Length),
        value: Decimal,
    ) -> Option<Length> {
        let exact = axis.along_unclamped((from, to), value)?;
        Some(if value == axis.low || value == axis.high {
            exact
        } else {
            self.device.snap(exact)
        })
    }

    /// The bars of the chart in its plot area `plot`, which run in the direction `direction`
    /// ([`BarDirection`]) and lie along its run as [`Clusters`] places them. A clustered bar runs
    /// from the category axis at `crossing` to its value; a stacked or 100%-stacked bar runs
    /// between its cumulative endpoints ([`bars::stacked_segments`]). A bar in a color has its
    /// value endpoints and its edges along the run on the layout device; a bar of a gradient has
    /// them at their exact places, with the gradient over its own box. When any bar series carries
    /// an explicit `<c:ser><c:spPr><a:ln>` outline, each series paints its filled bars and then
    /// its centered bar outlines, clipped to [`Self::lines_clip`]. On a target that draws the
    /// shadows of a chart's shapes ([`decisions::chart_shadows`]), the outer shadow of each series
    /// that casts one comes first, all its bars casting it together, every series' shadow before
    /// the first bar, inside [`Self::lines_clip`].
    fn bars(
        &self,
        chart: &Columns,
        (gap, overlap): (i64, i64),
        (axis, direction): (&ValueAxis, BarDirection),
        (plot, crossing): (Edges<Length>, Length),
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let (Some(clusters), Some(spans)) = (
            Clusters::of(chart, (gap, overlap), direction.run(plot)),
            bars::BarSpans::of(chart),
        ) else {
            return Vec::new();
        };
        let style = chart.style_effects(theme);
        let mut items = Vec::new();
        let mut any_outlined = false;
        let mut casts = Vec::new();
        let mut bevels = Vec::new();
        for (index, one) in (0_i64..).zip(chart.bar_series()) {
            let slot = usize::try_from(index).ok();
            let outline = slot
                .and_then(|slot| chart.series_outlines.get(slot))
                .and_then(|look| look.as_ref())
                .and_then(|look| look.line(theme));
            let first = items.len();
            let first_bevel = bevels.len();
            any_outlined |= self.push_series_bars(
                chart,
                (&clusters, &spans),
                (axis, direction, plot, crossing),
                (index, one, outline, chart.axis_forms.is_reversed()),
                theme,
                (&mut items, &mut bevels),
            );
            if let Some(slot) = slot {
                collect_bar_shadow_casts(
                    chart,
                    (slot, first..items.len()),
                    bevels.get(first_bevel..).unwrap_or_default(),
                    style.shadow.as_ref(),
                    &mut casts,
                );
            }
        }
        let mut drawn = Vec::new();
        self.apply_bar_shadows_and_bevels(
            chart,
            plot,
            &casts,
            &bevels,
            style.bevel,
            (&mut items, &mut drawn),
        );
        if any_outlined || clusters.mid_cat {
            drawn.push(Item::Group(Group {
                clip: Some(self.lines_clip(plot)),
                items,
                places: f_office_paint::GroupPlaces::Own,
                opacity: f_office_paint::Opacity::FULL,
                mask: None,
            }));
        } else {
            drawn.extend(items);
        }
        drawn
    }

    /// The outer shadow `shadow` that a chart's shape of the items `items` casts, with its
    /// picture's box held inside the clip `clip` ([`shadow::chart_items`]), or `None` when the
    /// theme does not give its color or it casts nothing.
    pub(super) fn chart_shadow(
        &self,
        shadow: &OuterShadow,
        clip: Edges<Length>,
        items: &[Item],
    ) -> Option<shadow::ChartShadow> {
        let cast = shadow::ChartCast {
            blur: shadow.blur,
            offset: shadow.offset(),
            scale: shadow.scale,
            color: shadow.color(&self.shaper.theme().shapes)?,
            clip,
        };
        shadow::chart_items(&cast, items)
    }

    /// The chart frame `frame` drawn inward to whole device dots, used to clip slice and data
    /// label shadows.
    pub(super) fn frame_shadow_clip(&self, frame: Edges<Length>) -> Edges<Length> {
        Edges {
            left: self.device.ceil(frame.left),
            top: self.device.ceil(frame.top),
            right: self.device.floor(frame.right),
            bottom: self.device.floor(frame.bottom),
        }
    }

    /// Appends the painted shape box of a data label (`box_look`) at `rect` inside chart `frame`:
    /// optional outer shadow clipped to [`Self::frame_shadow_clip`] when the target draws chart
    /// shadows, followed by its fill (linear gradient, preset pattern, or solid color) and its
    /// perimeter border.
    pub(super) fn push_label_box(
        &self,
        box_look: &DataLabelBox,
        rect: Edges<Length>,
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let looks = (&self.shaper.theme().shapes, &self.context.quirks);
        let mut box_items = Vec::new();
        if let Some(gradient) = &box_look.gradient {
            let corners = (
                Point {
                    x: rect.left,
                    y: rect.top,
                },
                Point {
                    x: rect.right,
                    y: rect.bottom,
                },
            );
            box_items.extend(gradient.item(corners, &looks.0.colors).map(Item::Gradient));
        } else {
            push_box_fill(&box_look.look, rect, looks, &mut box_items);
        }
        push_box_border(&box_look.look, rect, looks, &mut box_items);
        if box_items.is_empty() {
            return;
        }
        if decisions::chart_shadows(looks.1)
            && let Some(shadow) = &box_look.shadow
        {
            let clip = self.frame_shadow_clip(frame);
            if let Some(cast) = self.chart_shadow(shadow, clip, &box_items) {
                let shadow_items = match cast {
                    shadow::ChartShadow::Picture(pic) => vec![pic],
                    shadow::ChartShadow::Paths(paths) => paths,
                };
                items.push(Item::Group(Group {
                    clip: Some(GroupClip::rect(
                        clip.left,
                        clip.top,
                        clip.width(),
                        clip.height(),
                    )),
                    items: shadow_items,
                    places: f_office_paint::GroupPlaces::Own,
                    opacity: Opacity::FULL,
                    mask: None,
                }));
            }
        }
        items.extend(box_items);
    }

    /// Emits clipped bar shadows and replaces beveled bar rectangles with `Scene::Bevel` pictures.
    fn apply_bar_shadows_and_bevels(
        &self,
        chart: &Columns,
        plot: Edges<Length>,
        casts: &[(&OuterShadow, std::ops::Range<usize>)],
        bevels: &[(usize, usize, usize)],
        theme_bevel: Option<f_office_drawingml::effect::ShapeBevel>,
        (items, drawn): (&mut [Item], &mut Vec<Item>),
    ) {
        if !decisions::chart_shadows(&self.context.quirks) {
            return;
        }
        let clip = self.lines_clip_edges(plot);
        let shadows: Vec<Item> = casts
            .iter()
            .filter_map(|(shadow, range)| {
                self.chart_shadow(shadow, clip, items.get(range.clone())?)
            })
            .flat_map(shadow::ChartShadow::into_items)
            .collect();
        if !shadows.is_empty() {
            drawn.push(Item::Group(Group {
                clip: Some(self.lines_clip(plot)),
                items: shadows,
                places: f_office_paint::GroupPlaces::Own,
                opacity: f_office_paint::Opacity::FULL,
                mask: None,
            }));
        }
        for &(item_idx, slot, cat_idx) in bevels {
            if let Some(&bevel) = crate::chart::SeriesEffects::resolve_point(
                &chart.series_bevels,
                slot,
                cat_idx,
                theme_bevel.as_ref(),
            ) && let Some(item) = items.get_mut(item_idx)
                && let Some(beveled) = shadow::bevel_item_for(item, bevel)
            {
                *item = beveled;
            }
        }
    }

    /// Appends one bar series' filled bars and optional centered outlines to `items`; returns
    /// whether any outline was emitted.
    fn push_series_bars(
        &self,
        chart: &Columns,
        (clusters, spans): (&Clusters, &bars::BarSpans),
        (axis, direction, plot, crossing): (&ValueAxis, BarDirection, Edges<Length>, Length),
        (index, one, outline, reversed): (
            i64,
            &crate::chart::Series,
            Option<(Rgb, f_office_paint::Opacity, Length)>,
            bool,
        ),
        theme: &ShapeTheme,
        (items, bevels): (&mut Vec<Item>, &mut Vec<(usize, usize, usize)>),
    ) -> bool {
        let mut series_outlines = Vec::new();
        let slot = usize::try_from(index).ok();
        for (category, value) in (0_i64..).zip(&one.values) {
            let Some(value) = *value else {
                continue;
            };
            let paint = bar_paint_styled(
                slot.map(|s| (chart, s)),
                &one.fill,
                category,
                (theme, &self.context.quirks),
            );
            let inversion = (slot.zip(usize::try_from(category).ok()))
                .and_then(|place| inverted::of_bar(chart, place, value));
            let (paint, outline) = match inversion {
                Some(inversion) => inverted::paint_and_line(inversion, (paint, outline), theme),
                None => (paint, outline),
            };
            if paint.is_none() && outline.is_none() {
                continue;
            }
            let exact = inversion.is_some() || matches!(paint, Some(BarPaint::Gradient(_)));
            let Some((run, values)) = self.bar_bounds(
                (clusters, spans),
                (axis, direction, plot, crossing),
                (index, category, value),
                (exact, reversed),
            ) else {
                continue;
            };
            if let Some(paint) = paint
                && let Some(item) = bar_paint_item(direction, run, values, (paint, theme))
            {
                if let (Some(slot), Ok(cat_idx)) = (slot, usize::try_from(category)) {
                    bevels.push((items.len(), slot, cat_idx));
                }
                items.push(item);
            }
            if let Some((rgb, opacity, width)) = outline {
                let rect = direction.rect(run, values, Rgb::WHITE);
                let edges = Edges {
                    left: rect.x,
                    top: rect.y,
                    right: rect.x + rect.width,
                    bottom: rect.y + rect.height,
                };
                let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
                push_rect_outline(edges, paint, width, &mut series_outlines);
            }
        }
        let drew_outline = !series_outlines.is_empty();
        items.extend(series_outlines);
        drew_outline
    }

    /// The `(run, values)` bounds of one bar of series `index` at `category`, or `None` when empty
    /// or out of bounds. When `exact` is true (a gradient fill or an inverted bar), coordinates stay
    /// unsnapped, also at the category axis.
    fn bar_bounds(
        &self,
        (clusters, spans): (&Clusters, &bars::BarSpans),
        (axis, direction, plot, crossing): (&ValueAxis, BarDirection, Edges<Length>, Length),
        (index, category, value): (i64, i64, Decimal),
        (exact, reversed): (bool, bool),
    ) -> Option<((Length, Length), (Length, Length))> {
        let start = clusters.start((category, index))?;
        let (from_val, to_val) = spans.endpoints((index, category), (axis.crossing, value))?;
        if from_val.cmp(&to_val).is_eq() {
            return None;
        }
        let span = direction.values(plot);
        let snap = |at: Length| if exact { at } else { self.device.snap(at) };
        let from_px = if from_val == axis.crossing && !exact {
            crossing
        } else {
            snap(axis.along(span, from_val)?)
        };
        let to_px = snap(axis.along(span, to_val)?);
        let (first, last) = direction.part_in(plot, start, clusters.thickness, reversed);
        let (run, values) = (
            (snap(first), snap(last)),
            (from_px.min(to_px), from_px.max(to_px)),
        );
        (run.1 > run.0 && values.1 > values.0).then_some((run, values))
    }

    /// The line of each series in the plot area, in the width of its look with round caps and
    /// round joins, through its points at their values' heights and across at
    /// [`Self::point_across`], each placed on the layout device as [`Self::place`] places the
    /// gridlines, in straight pieces or in a smooth line's curves ([`smooth::curves`]) as its
    /// look's form says, and after it the series' markers on the device's dots around its points'
    /// exact places ([`marker_items`]). A series without a line draws its markers alone. A
    /// scatter chart's lines, and not its markers, show only inside [`Self::lines_clip`], and a
    /// line chart's too on a target that clips them ([`decisions::chart_line_clip`]). A line of
    /// a preset dash is its dashes ([`dash_lengths`]); `None` when one would take more than
    /// [`MAX_CHART_LINE_DASHES`].
    fn series_lines(
        &self,
        chart: &Columns,
        looks: &[LineLook],
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        plot: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let theme = &self.shaper.theme().shapes;
        let clip = match across {
            Across::Bands => {
                decisions::chart_line_clip(&self.context.quirks).then(|| self.lines_clip(plot))
            }
            Across::Values(..) => Some(self.lines_clip(plot)),
        };
        let stacked = bars::stacked_line_values(chart)?;
        let offset = chart.bar_series().len();
        let mut items = Vec::new();
        let mut casts = Vec::new();
        for (index, (one, look)) in chart.line_series().iter().zip(looks).enumerate() {
            let width = look
                .width
                .map(|width| line_width(width, theme, CHART_STYLE_LINE_STYLES));
            if width == Some(None) {
                continue;
            }
            let values = stacked
                .get(index)
                .map_or(one.values.as_slice(), Vec::as_slice);
            let series_axis = line_axis_for(chart, index, axis, secondary);
            let Some(points) = self.series_points(
                chart,
                (series_axis, across),
                plot,
                (offset + index, values, clip.is_some()),
            ) else {
                continue;
            };
            let empty_slots = chart
                .empty_date_slots
                .get(offset + index)
                .map(Vec::as_slice);
            let first = items.len();
            let stroke_end = match &one.fill {
                SeriesFill::Gradient(gradient) => {
                    items.extend(gradient_line_runs_items(
                        look,
                        &points,
                        (empty_slots, chart.span_blanks.is_span()),
                        width.flatten(),
                        (gradient, theme, clip.as_ref()),
                    )?);
                    items.len()
                }
                SeriesFill::Color(fill) => {
                    let vary = (offset + index == 0)
                        .then_some(chart.vary_points.as_ref())
                        .flatten();
                    self.append_solid_line_series(
                        (fill, look, vary),
                        &points,
                        (empty_slots, chart.span_blanks.is_span()),
                        (width.flatten(), plot, clip.as_ref()),
                        &mut items,
                    )?
                }
                _ => first,
            };
            if stroke_end > first {
                casts.push((offset + index, first..stroke_end));
            }
        }
        if let Some(shadows) = self.line_shadow_group(chart, plot, &casts, &items) {
            let mut drawn = Vec::with_capacity(items.len() + 1);
            drawn.push(shadows);
            drawn.extend(items);
            return Some(drawn);
        }
        Some(items)
    }

    /// Emits clipped outer shadows for line and scatter series that explicitly write
    /// `<a:outerShdw>` on `<c:ser><c:spPr><a:effectLst>`. Theme `effectStyleLst` shadows from
    /// chart style rows do not apply to line strokes, and markers do not cast the series'
    /// line-level shadow.
    fn line_shadow_group(
        &self,
        chart: &Columns,
        plot: Edges<Length>,
        casts: &[(usize, std::ops::Range<usize>)],
        items: &[Item],
    ) -> Option<Item> {
        if !decisions::chart_shadows(&self.context.quirks) || chart.series_shadows.is_empty() {
            return None;
        }
        let clip = self.lines_clip_edges(plot);
        let mut shadows = Vec::new();
        for (slot, range) in casts {
            let Some(shadow) =
                crate::chart::SeriesEffects::resolve_series(&chart.series_shadows, *slot, None)
            else {
                continue;
            };
            let Some(slice) = items.get(range.clone()) else {
                continue;
            };
            let unwrapped = unwrap_clipped_line_items(slice);
            if let Some(cast) = self.chart_shadow(shadow, clip, &unwrapped) {
                shadows.extend(cast.into_items());
            }
        }
        (!shadows.is_empty()).then(|| {
            Item::Group(Group {
                clip: Some(self.lines_clip(plot)),
                items: shadows,
                places: f_office_paint::GroupPlaces::Own,
                opacity: f_office_paint::Opacity::FULL,
                mask: None,
            })
        })
    }

    /// Appends the solid-colored line runs and optional markers of one line or scatter series,
    /// returning the `items` index immediately after the line stroke runs (before markers).
    fn append_solid_line_series(
        &self,
        (fill, look, vary): (&DrawColor, &LineLook, Option<&crate::chart::VaryPoints>),
        points: &[Option<(Point, Point)>],
        (empty_slots, span_blanks): (Option<&[bool]>, bool),
        (width, plot, clip): (Option<Length>, Edges<Length>, Option<&GroupClip>),
        items: &mut Vec<Item>,
    ) -> Option<usize> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, alpha)) = fill.resolve(&theme.colors) else {
            return Some(items.len());
        };
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
        if let Some(vary) = vary.filter(|v| v.vary_line && !v.colors.is_empty()) {
            items.extend(self.varied_line_runs_items(
                look,
                points,
                (empty_slots, span_blanks),
                (&vary.colors, width, clip),
            )?);
        } else {
            items.extend(line_runs_items(
                look,
                points,
                (empty_slots, span_blanks),
                width,
                (paint, clip),
            )?);
        }
        let stroke_end = items.len();
        let Some(marker) = &look.marker else {
            return Some(stroke_end);
        };
        let mut raw_idx = 0_usize;
        for (point_index, item) in points.iter().copied().enumerate() {
            let populated =
                empty_slots.is_none_or(|empty| !empty.get(point_index).copied().unwrap_or(false));
            let color_idx = if empty_slots.is_some() {
                raw_idx
            } else {
                point_index
            };
            if populated {
                raw_idx += 1;
            }
            let Some((_, place)) = item else {
                continue;
            };
            let outside = clip.is_some()
                && (place.x < plot.left
                    || place.x > plot.right
                    || place.y < plot.top
                    || place.y > plot.bottom);
            if !outside {
                if let Some(point_color) = vary.and_then(|v| v.colors.get(color_idx)) {
                    let point_marker = Marker {
                        style_color: Some(point_color.clone()),
                        ..marker.clone()
                    };
                    items.extend(marker_items(
                        &point_marker,
                        place,
                        (fill, paint),
                        (theme, &self.context.quirks),
                        &self.device,
                    ));
                } else {
                    items.extend(marker_items(
                        marker,
                        place,
                        (fill, paint),
                        (theme, &self.context.quirks),
                        &self.device,
                    ));
                }
            }
        }
        Some(stroke_end)
    }

    /// Strokes each consecutive segment `(prev -> idx)` of a bare single-series varied line or
    /// scatter chart in destination point `idx`'s style palette color (`colors[idx]`).
    fn varied_line_runs_items(
        &self,
        look: &LineLook,
        points: &[Option<(Point, Point)>],
        (empty_date_slots, span_blanks): (Option<&[bool]>, bool),
        (colors, width, clip): (&[DrawColor], Option<Length>, Option<&GroupClip>),
    ) -> Option<Vec<Item>> {
        let Some(width) = width else {
            return Some(Vec::new());
        };
        let theme = &self.shaper.theme().shapes;
        let indexed: Vec<Option<(usize, Point)>> = points
            .iter()
            .enumerate()
            .filter(|(slot, pt)| {
                if span_blanks {
                    pt.is_some()
                } else {
                    !empty_date_slots
                        .and_then(|empty| empty.get(*slot).copied())
                        .unwrap_or(false)
                }
            })
            .map(|(slot, pt)| pt.map(|(drawn, _)| (slot, drawn)))
            .collect();
        let mut items = Vec::new();
        for run in indexed.split(Option::is_none) {
            let mut prev: Option<Point> = None;
            for &(idx, drawn) in run.iter().flatten() {
                if let Some(from) = prev
                    && let Some(seg_color) = colors.get(idx).and_then(|c| c.resolve(&theme.colors))
                {
                    let paint = decisions::translucent_paint(&self.context.quirks, seg_color);
                    items.extend(line_item(
                        look,
                        vec![from, drawn],
                        Some(width),
                        (paint, clip),
                    )?);
                }
                prev = Some(drawn);
            }
        }
        Some(items)
    }

    /// Vertical `(min_y, max_y, count)` span of all non-blank plotted line values at category `cat`
    /// in `plot`, using `stacked` values when the line chart stacks. Returns `Err(())` if placing a
    /// non-blank value fails.
    fn line_category_span(
        &self,
        chart: &Columns,
        stacked: &[Vec<Option<Decimal>>],
        (axis, plot): (&ValueAxis, Edges<Length>),
        cat: usize,
    ) -> Result<Option<(Length, Length, usize)>, ()> {
        let mut span: Option<(Length, Length, usize)> = None;
        for (index, one) in chart.line_series().iter().enumerate() {
            let values = stacked
                .get(index)
                .map_or(one.values.as_slice(), Vec::as_slice);
            let Some(value) = values.get(cat).copied().flatten() else {
                continue;
            };
            let y = self.place(axis, (plot.bottom, plot.top), value).ok_or(())?;
            span = Some(match span {
                Some((lo, hi, n)) => (lo.min(y), hi.max(y), n + 1),
                None => (y, y, 1),
            });
        }
        Ok(span)
    }

    /// Appends drop lines (`c:dropLines`) and then high-low lines (`c:hiLowLines`) of a line chart
    /// onto `items`, painted after the series lines.
    fn append_line_extras(
        &self,
        chart: &Columns,
        extras: &LineExtras,
        (axis, plot, crossing): (&ValueAxis, Edges<Length>, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let stacked = bars::stacked_line_values(chart)?;
        self.append_drop_and_hi_low(chart, &stacked, extras, (axis, plot, crossing), items)?;
        if let Some(ud) = &extras.up_down_bars {
            self.append_up_down_bars(chart, &stacked, ud, (axis, plot), items)?;
        }
        Some(())
    }

    fn append_drop_and_hi_low(
        &self,
        chart: &Columns,
        stacked: &[Vec<Option<Decimal>>],
        extras: &LineExtras,
        (axis, plot, crossing): (&ValueAxis, Edges<Length>, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let mut drop_items = Vec::new();
        let mut hi_low_items = Vec::new();
        for cat in 0..chart.categories {
            let Some((min_y, max_y, count)) = self
                .line_category_span(chart, stacked, (axis, plot), cat)
                .ok()?
            else {
                continue;
            };
            let (x, _) =
                self.point_across(chart, Across::Bands, plot, (0, i64::try_from(cat).ok()?))?;
            if let Some(look) = &extras.drop_lines {
                let y0 = crossing.min(min_y).max(plot.top);
                let y1 = crossing.max(max_y).min(plot.bottom);
                if y1 > y0 {
                    drop_items.extend(self.chart_upright(look, (y0, y1), x));
                }
            }
            if let Some(look) = extras.hi_low_lines.as_ref().filter(|_| count >= 2) {
                let y0 = min_y.max(plot.top);
                let y1 = max_y.min(plot.bottom);
                if y1 > y0 {
                    hi_low_items.extend(self.chart_upright(look, (y0, y1), x));
                }
            }
        }
        items.extend(drop_items);
        items.extend(hi_low_items);
        Some(())
    }

    /// Appends `<c:upDownBars>` rising (`close > open`) then falling/flat (`close <= open`) bars
    /// between the first and last line/stock series at each category.
    fn append_up_down_bars(
        &self,
        chart: &Columns,
        stacked: &[Vec<Option<Decimal>>],
        ud: &crate::chart::UpDownBars,
        (axis, plot): (&ValueAxis, Edges<Length>),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let line_series = chart.line_series();
        let (Some(first_s), Some(last_s)) = (line_series.first(), line_series.last()) else {
            return Some(());
        };
        if line_series.len() < 2 || chart.categories == 0 {
            return Some(());
        }
        let first_vals = stacked
            .first()
            .map_or(first_s.values.as_slice(), Vec::as_slice);
        let last_vals = stacked
            .get(line_series.len() - 1)
            .map_or(last_s.values.as_slice(), Vec::as_slice);
        let slot_units = plot.width().units() / i64::try_from(chart.categories).ok()?;
        let denom = PERCENT + ud.gap_width.max(0);
        let bar_w = Length::from_units(slot_units * PERCENT / denom);
        let half_w = bar_w.div_toward_zero(2);
        let looks = (&self.shaper.theme().shapes, &self.context.quirks);
        let mut up_items = Vec::new();
        let mut down_items = Vec::new();
        for cat in 0..chart.categories {
            let (Some(open), Some(close)) = (
                first_vals.get(cat).copied().flatten(),
                last_vals.get(cat).copied().flatten(),
            ) else {
                continue;
            };
            let (x, _) =
                self.point_across(chart, Across::Bands, plot, (0, i64::try_from(cat).ok()?))?;
            let y_open = self.place(axis, (plot.bottom, plot.top), open)?;
            let y_close = self.place(axis, (plot.bottom, plot.top), close)?;
            let rect = Edges {
                left: x - half_w,
                top: y_open.min(y_close).max(plot.top),
                right: x + half_w,
                bottom: y_open.max(y_close).min(plot.bottom),
            };
            if close > open {
                push_box_fill(&ud.up, rect, looks, &mut up_items);
                push_box_border(&ud.up, rect, looks, &mut up_items);
            } else {
                let down_rect = if rect.bottom <= rect.top {
                    Edges {
                        bottom: rect.top + CHART_UP_DOWN_ZERO_HEIGHT,
                        ..rect
                    }
                } else {
                    rect
                };
                push_box_fill(&ud.down, down_rect, looks, &mut down_items);
                push_box_border(&ud.down, down_rect, looks, &mut down_items);
            }
        }
        items.extend(up_items);
        items.extend(down_items);
        Some(())
    }

    /// Each point of the series `index` as drawn on its line, and its exact place, in the plot
    /// area `plot`, `None` at a blank point; outer `None` when a non-blank point has no place.
    fn series_points(
        &self,
        chart: &Columns,
        (axis, across): (&ValueAxis, Across<'_>),
        plot: Edges<Length>,
        (index, values, unclamped): (usize, &[Option<Decimal>], bool),
    ) -> Option<Vec<Option<(Point, Point)>>> {
        (0_i64..)
            .zip(values)
            .map(|(point, value)| {
                let Some(value) = value.filter(|_| !across.lacks_x(index, point)) else {
                    return Some(None);
                };
                let (x, exact_x) = self.point_across(chart, across, plot, (index, point))?;
                let (y, exact_y) = if unclamped {
                    (
                        self.place_unclamped(axis, (plot.bottom, plot.top), value)?,
                        axis.along_unclamped((plot.bottom, plot.top), value)?,
                    )
                } else {
                    (
                        self.place(axis, (plot.bottom, plot.top), value)?,
                        axis.along((plot.bottom, plot.top), value)?,
                    )
                };
                Some(Some((
                    Point { x, y },
                    Point {
                        x: exact_x,
                        y: exact_y,
                    },
                )))
            })
            .collect()
    }

    /// Where the point `point` of the series `index` lies across the plot area `plot`, as drawn
    /// on the layout device and exactly: in the middle of its category's band, the drawn place
    /// on the device; or at its x value's place on a scatter chart's x axis
    /// ([`Self::place`]). `None` for a chart without categories or a point without an x
    /// value.
    fn point_across(
        &self,
        chart: &Columns,
        across: Across<'_>,
        plot: Edges<Length>,
        (index, point): (usize, i64),
    ) -> Option<(Length, Length)> {
        match across {
            Across::Bands => {
                let count = i64::try_from(chart.categories).ok()?;
                let exact = areas::category_x(
                    plot,
                    count,
                    point,
                    chart.category_cross(),
                    chart.axis_forms.is_reversed(),
                )?;
                Some((self.device.snap(exact), exact))
            }
            Across::Values(x_axis, x_values) => {
                let x = (*x_values.get(index)?.get(usize::try_from(point).ok()?)?)?;
                let span = (plot.left, plot.right);
                Some((
                    self.place_unclamped(&x_axis, span, x)?,
                    x_axis.along_unclamped(span, x)?,
                ))
            }
        }
    }

    /// The `<c:plotArea><c:spPr>` fill across `plot`, painted before gridlines.
    pub(super) fn plot_area_fill(&self, chart: &Columns, plot: Edges<Length>) -> Vec<Item> {
        let picture = chart.plot_area_picture.as_ref();
        let mut items = Vec::from_iter(picture.and_then(|picture| picture.item(plot)));
        if let Some(look) = &chart.plot_area_look {
            push_box_fill(
                look,
                plot,
                (&self.shaper.theme().shapes, &self.context.quirks),
                &mut items,
            );
        }
        items
    }

    /// The `<c:plotArea><c:spPr>` border centered on `plot`, painted after gridlines and before
    /// series bars, lines, or areas.
    pub(super) fn plot_area_border(&self, chart: &Columns, plot: Edges<Length>) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(look) = &chart.plot_area_look {
            push_box_border(
                look,
                plot,
                (&self.shaper.theme().shapes, &self.context.quirks),
                &mut items,
            );
        }
        items
    }

    /// The value axis' minor gridlines in `plot`, painted immediately before major gridlines.
    fn minor_gridlines(
        &self,
        chart: &Columns,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.minor_gridlines else {
            return Vec::new();
        };
        self.axis_minor_gridlines(look, (axis, chart.scale.minor_unit, direction), plot)
    }

    /// A scatter chart's vertical x-axis minor gridlines in `plot`, painted immediately before
    /// scatter x-axis major gridlines.
    fn x_minor_gridlines(
        &self,
        chart: &Columns,
        x_axis: &ValueAxis,
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.x_minor_gridlines else {
            return Vec::new();
        };
        let minor_unit = match &chart.group {
            ChartGroup::Scatter { x_scale, .. } => x_scale.minor_unit,
            ChartGroup::Bubble(b) => b.x_scale.minor_unit,
            _ => None,
        };
        self.axis_minor_gridlines(look, (x_axis, minor_unit, BarDirection::Right), plot)
    }

    /// Minor gridlines of `axis` in `look`, running across `direction.run_ends(plot)` at each
    /// minor tick from [`ValueAxis::minor_labels`].
    fn axis_minor_gridlines(
        &self,
        look: &ShapeLook,
        (axis, explicit_minor, direction): (&ValueAxis, Option<Decimal>, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let positions: Vec<Length> = axis
            .minor_labels(explicit_minor)
            .into_iter()
            .filter_map(|value| self.place(axis, direction.values(plot), value))
            .collect();
        self.gridline_set(
            look,
            direction == BarDirection::Up,
            direction.run_ends(plot),
            &positions,
        )
    }

    /// The value axis' major gridlines in the plot area `plot` across its run, one at each
    /// label but the crossing, before the bars, placed as [`Self::place`] places them on the
    /// value axis that runs in the direction `direction`.
    fn gridlines(
        &self,
        chart: &Columns,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.gridlines else {
            return Vec::new();
        };
        let axis_drawn = chart.axis.line(&self.shaper.theme().shapes).is_some();
        self.axis_gridlines(look, axis_drawn, (axis, direction), plot)
    }

    /// A scatter chart's vertical x-axis major gridlines in `plot` from `plot.top` to
    /// `plot.bottom`, skipping `x_axis.crossing` when the left value-axis line is drawn.
    fn x_gridlines(&self, chart: &Columns, x_axis: &ValueAxis, plot: Edges<Length>) -> Vec<Item> {
        let Some(look) = &chart.x_gridlines else {
            return Vec::new();
        };
        let axis_drawn = chart.value_axis.line(&self.shaper.theme().shapes).is_some();
        self.axis_gridlines(look, axis_drawn, (x_axis, BarDirection::Right), plot)
    }

    /// A 2-D category chart's major gridlines (`<c:catAx><c:majorGridlines>`) running along the
    /// value-axis span (`direction.value_ends(plot)`): at the `n + 1` category slot boundaries for
    /// `crossBetween="between"` (`0..=n`), or at the `n` point positions for `crossBetween="midCat"`
    /// (`0..n` across `n - 1` intervals), omitting edge `0` when the value-axis line is drawn.
    fn category_gridlines(
        &self,
        chart: &Columns,
        direction: BarDirection,
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.x_gridlines else {
            return Vec::new();
        };
        let Ok(count) = i64::try_from(chart.categories) else {
            return Vec::new();
        };
        let cross = chart.category_cross();
        let reversed = chart.axis_forms.is_reversed();
        let axis_drawn = chart.value_axis.line(&self.shaper.theme().shapes).is_some();
        let run = direction.run(plot);
        let span = direction.value_ends(plot);
        let positions: Vec<Length> = if cross.start_mid == cross.end_mid {
            let steps = if cross.both_mid() { count - 1 } else { count };
            if steps <= 0 {
                return Vec::new();
            }
            let start = i64::from(axis_drawn);
            (start..=steps)
                .filter_map(|edge| {
                    Some(direction.at_in(
                        plot,
                        run.checked_mul(edge)?.div_toward_zero(steps),
                        reversed,
                    ))
                })
                .collect()
        } else {
            let start = i64::from(axis_drawn && cross.start_mid);
            (start..count)
                .filter_map(|edge| {
                    let offset = areas::category_offset(run, count, edge, cross)?;
                    Some(direction.at_in(plot, offset, reversed))
                })
                .collect()
        };
        self.gridline_set(look, direction == BarDirection::Right, span, &positions)
    }

    /// Major gridlines of `axis` in `look`, running across `direction.run_ends(plot)` at each
    /// major label placed by [`Self::place`], omitting `axis.crossing` when `axis_drawn`.
    fn axis_gridlines(
        &self,
        look: &ShapeLook,
        axis_drawn: bool,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let positions: Vec<Length> = axis
            .labels()
            .filter(|&value| !axis_drawn || value != axis.crossing)
            .filter_map(|value| self.place(axis, direction.values(plot), value))
            .collect();
        self.gridline_set(
            look,
            direction == BarDirection::Up,
            direction.run_ends(plot),
            &positions,
        )
    }

    /// Draws a set of parallel chart gridlines in `look`: as individual solid rectangles when
    /// solid, or as one compound path filled with `look`'s gradient across the tight bounding box
    /// of all drawn gridlines in the group (matching Word for Windows).
    fn gridline_set(
        &self,
        look: &ShapeLook,
        horizontal: bool,
        (from, to): (Length, Length),
        positions: &[Length],
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        if !look.has_line_gradient(theme) {
            return positions
                .iter()
                .flat_map(|&at| {
                    if horizontal {
                        self.chart_rule(look, (from, to), at)
                    } else {
                        self.chart_upright(look, (from, to), at)
                    }
                })
                .collect();
        }
        let Some((_, _, width)) = look.line(theme) else {
            return Vec::new();
        };
        let mut commands = Vec::new();
        let mut bounds: Option<Edges<Length>> = None;
        for &at in positions {
            let centerline = if horizontal {
                Edges {
                    left: from,
                    top: at,
                    right: to,
                    bottom: at,
                }
            } else {
                Edges {
                    left: at,
                    top: from,
                    right: at,
                    bottom: to,
                }
            };
            let edge = look.stroke_gradient_box(centerline, width);
            let rect = Rect {
                x: edge.left,
                y: edge.top,
                width: edge.width(),
                height: edge.height(),
                color: Rgb::BLACK,
            };
            let Some(cmds) = rect_commands(&rect) else {
                continue;
            };
            commands.extend(cmds);
            bounds = Some(match bounds {
                Some(b) => Edges {
                    left: b.left.min(edge.left),
                    top: b.top.min(edge.top),
                    right: b.right.max(edge.right),
                    bottom: b.bottom.max(edge.bottom),
                },
                None => edge,
            });
        }
        let Some(bounds) = bounds else {
            return Vec::new();
        };
        gradient_stroke_item(look, commands, FillRule::NonZero, bounds, theme)
            .into_iter()
            .collect()
    }

    /// The value axis' line along the plot area's edge at the start of its run, the left edge
    /// for bars that run up and the bottom for bars that run right ([`BarDirection`]), then its
    /// tick marks outside the plot area when it draws them ([`Columns::ticks`]): one at each
    /// label, the crossing too, placed as [`Self::place`] places them,
    /// [`LabelLines::top_part`] of the labels long, in the axis line's look.
    fn value_axis(
        &mut self,
        chart: &Columns,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        self.value_axis_at_x(chart, (axis, direction), plot, None)
    }

    /// Value axis line and major/minor tick marks, placing a vertical scatter/bubble Y-axis at
    /// `x_axis.crossing` when `x_axis` is provided and `crossing > low`.
    fn value_axis_at_x(
        &mut self,
        chart: &Columns,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
        x_axis: Option<&ValueAxis>,
    ) -> Vec<Item> {
        let base_reversed = match direction {
            BarDirection::Up => {
                primary_value_at_right(chart) || x_axis.is_some_and(|x| y_turns_away(chart, x))
            }
            BarDirection::Right => chart.axis_forms.is_reversed(),
        };
        let reversed = base_reversed ^ (chart.value_crossing == crate::chart::ValueCrossing::Max);
        let axis_at = self.resolve_value_axis_at(chart, direction, plot, x_axis);
        let mut items = self.run_line(
            &chart.value_axis,
            direction,
            direction.value_ends(plot),
            axis_at,
        );
        if !chart.ticks.value.is_drawn() {
            return items;
        }
        let Some(lines) = self.value_lines(chart) else {
            return items;
        };
        let outward_positive = (direction == BarDirection::Right) ^ reversed;
        if let Some(span) = tick_span(
            chart.ticks.value.major,
            axis_at,
            lines.top_part(),
            outward_positive,
        ) {
            self.append_value_ticks(
                &chart.value_axis,
                (axis, direction, plot),
                span,
                axis.labels(),
                &mut items,
            );
        }
        if let Some(span) = tick_span(
            chart.ticks.value.minor,
            axis_at,
            lines.minor_tick(),
            outward_positive,
        ) {
            self.append_value_ticks(
                &chart.value_axis,
                (axis, direction, plot),
                span,
                axis.minor_steps(chart.scale.minor_unit),
                &mut items,
            );
        }
        items
    }

    fn resolve_value_axis_at(
        &self,
        chart: &Columns,
        direction: BarDirection,
        plot: Edges<Length>,
        x_axis: Option<&ValueAxis>,
    ) -> Length {
        if let Some(x_ax) = x_axis
            && direction == BarDirection::Up
            && !x_ax.crossing_at_start()
            && let Some(x) = self.place(x_ax, (plot.left, plot.right), x_ax.crossing)
        {
            x
        } else {
            value_axis_at(chart, plot, direction)
        }
    }

    fn append_value_ticks(
        &self,
        line: &f_office_drawingml::shape::ShapeLook,
        (axis, direction, plot): (&ValueAxis, BarDirection, Edges<Length>),
        span: (Length, Length),
        steps: impl IntoIterator<Item = Decimal>,
        items: &mut Vec<Item>,
    ) {
        for value in steps {
            if let Some(at) = self.place(axis, direction.values(plot), value) {
                items.extend(self.value_line(line, direction, span, at));
            }
        }
    }

    /// The axis line and major/minor tick marks of a combination chart's secondary right value
    /// axis along `plot.right`.
    fn secondary_value_axis(
        &mut self,
        sec: &SecondaryValueAxis,
        axis: &ValueAxis,
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let mut items = self.chart_upright(&sec.line, (plot.top, plot.bottom), plot.right);
        if !sec.ticks.is_drawn() {
            return items;
        }
        let Some(lines) = self.lines_of(&styled_props(&sec.font, sec.label_size, sec.style)) else {
            return items;
        };
        if let Some(span) = tick_span(sec.ticks.major, plot.right, lines.top_part(), true) {
            for value in axis.labels() {
                if let Some(y) = self.place(axis, (plot.bottom, plot.top), value) {
                    items.extend(self.chart_rule(&sec.line, span, y));
                }
            }
        }
        if let Some(span) = tick_span(sec.ticks.minor, plot.right, lines.minor_tick(), true) {
            for value in axis.minor_steps(sec.scale.minor_unit) {
                if let Some(y) = self.place(axis, (plot.bottom, plot.top), value) {
                    items.extend(self.chart_rule(&sec.line, span, y));
                }
            }
        }
        items
    }

    /// The tick marks of the axis across below the axis at `crossing`: the category axis' at
    /// the edges of the bands ([`Self::category_ticks`]), or a scatter chart's x axis' at its
    /// labels ([`Self::x_ticks`]).
    fn ticks_across(
        &mut self,
        chart: &Columns,
        across: Across<'_>,
        plot: Edges<Length>,
        (crossing, at_end): (Length, bool),
    ) -> Vec<Item> {
        match across {
            Across::Bands => {
                self.category_ticks(chart, (plot, BarDirection::Up), (crossing, at_end))
            }
            Across::Values(x_axis, _) => self.x_ticks(chart, &x_axis, plot, (crossing, at_end)),
        }
    }

    /// The category axis' major and minor tick marks on its line at `crossing`, when drawn
    /// ([`Columns::ticks`]): major ticks at each band boundary (or at `chart.date_major_ticks`
    /// for a stepped `<c:dateAx>`, length [`LabelLines::top_part`]) and minor ticks at each
    /// interval midpoint plus the far end (length [`LabelLines::minor_tick`]), in the axis line's
    /// look. Suppressed when a data table is present.
    fn category_ticks(
        &mut self,
        chart: &Columns,
        (plot, direction): (Edges<Length>, BarDirection),
        (crossing, at_end): (Length, bool),
    ) -> Vec<Item> {
        if !chart.ticks.category.is_drawn() || chart.data_table.is_some() {
            return Vec::new();
        }
        let Some(lines) = self.label_lines(chart) else {
            return Vec::new();
        };
        let Ok(count) = i64::try_from(chart.categories) else {
            return Vec::new();
        };
        if count == 0 {
            return Vec::new();
        }
        let cross = chart.category_cross();
        let reversed = chart.axis_forms.is_reversed();
        let run = direction.run(plot);
        let outward_positive = (direction == BarDirection::Up) ^ at_end;
        let offsets = category_tick_offsets(chart, run, count, cross);
        let mut items = Vec::new();
        if let Some(span) = tick_span(
            chart.ticks.category.major,
            crossing,
            lines.top_part(),
            outward_positive,
        ) {
            for &offset in &offsets {
                let at = direction.at_in(plot, offset, reversed);
                items.extend(self.run_line(&chart.axis, direction, span, at));
            }
        }
        if let Some(span) = tick_span(
            chart.ticks.category.minor,
            crossing,
            lines.minor_tick(),
            outward_positive,
        ) {
            let mut minor_offsets: Vec<Length> = offsets
                .iter()
                .zip(offsets.iter().skip(1))
                .map(|(&a, &b)| a + (b - a).div_toward_zero(2))
                .collect();
            if let Some(&last) = offsets.last() {
                minor_offsets.push(last);
            }
            for offset in minor_offsets {
                let at = direction.at_in(plot, offset, reversed);
                items.extend(self.run_line(&chart.axis, direction, span, at));
            }
        }
        items
    }

    /// A line of a chart in `look` at the value axis' place `at`, from `from` to `to` along the
    /// run ([`BarDirection`]): across a plot area whose bars run up, up one whose bars run
    /// right.
    fn value_line(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        direction: BarDirection,
        (from, to): (Length, Length),
        at: Length,
    ) -> Vec<Item> {
        match direction {
            BarDirection::Up => self.chart_rule(look, (from, to), at),
            BarDirection::Right => self.chart_upright(look, (from, to), at),
        }
    }

    /// A line of a chart in `look` at the run's place `at`, from `from` to `to` along the value
    /// axis ([`BarDirection`]): up a plot area whose bars run up, across one whose bars run
    /// right.
    fn run_line(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        direction: BarDirection,
        (from, to): (Length, Length),
        at: Length,
    ) -> Vec<Item> {
        match direction {
            BarDirection::Up => self.chart_upright(look, (from, to), at),
            BarDirection::Right => self.chart_rule(look, (from, to), at),
        }
    }

    /// A line of a chart from `top` to `bottom` down, centered on `x`, in the color and the
    /// width of `look`'s line, or nothing for a look without a line.
    pub(super) fn chart_upright(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        (top, bottom): (Length, Length),
        x: Length,
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, alpha, width)) = look.line(theme) else {
            return Vec::new();
        };
        let centerline = Edges {
            left: x,
            top,
            right: x,
            bottom,
        };
        if look.has_line_gradient(theme) {
            return self.chart_gradient_line(look, centerline, width);
        }
        if look.has_line_dash(theme) {
            return self.chart_dashed_line(look, centerline, (rgb, alpha, width));
        }
        let rect = Rect {
            x: x - width.div_toward_zero(2),
            y: top,
            width,
            height: bottom - top,
            color: Rgb::BLACK,
        };
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
        vec![paint.layered_item(Item::Rect(Rect {
            color: paint.color,
            ..rect
        }))]
    }

    /// A line of a chart from `left` to `right` across, centered on `y`, in the color and the
    /// width of `look`'s line, or nothing for a look without a line.
    pub(super) fn chart_rule(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        (left, right): (Length, Length),
        y: Length,
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, alpha, width)) = look.line(theme) else {
            return Vec::new();
        };
        let centerline = Edges {
            left,
            top: y,
            right,
            bottom: y,
        };
        if look.has_line_gradient(theme) {
            return self.chart_gradient_line(look, centerline, width);
        }
        if look.has_line_dash(theme) {
            return self.chart_dashed_line(look, centerline, (rgb, alpha, width));
        }
        let rect = Rect {
            x: left,
            y: y - width.div_toward_zero(2),
            width: right - left,
            height: width,
            color: Rgb::BLACK,
        };
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
        vec![paint.layered_item(Item::Rect(Rect {
            color: paint.color,
            ..rect
        }))]
    }

    /// Paints a single axis-aligned chart line across `centerline` using `look`'s gradient stroke
    /// over `look.stroke_gradient_box(centerline, width)`.
    fn chart_gradient_line(
        &self,
        look: &ShapeLook,
        centerline: Edges<Length>,
        width: Length,
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let bounds = look.stroke_gradient_box(centerline, width);
        let rect = Rect {
            x: bounds.left,
            y: bounds.top,
            width: bounds.width(),
            height: bounds.height(),
            color: Rgb::BLACK,
        };
        let Some(cmds) = rect_commands(&rect) else {
            return Vec::new();
        };
        gradient_stroke_item(look, cmds, FillRule::NonZero, bounds, theme)
            .into_iter()
            .collect()
    }

    /// Paints a dashed axis-aligned chart line across `frame` using `look`'s resolved dash pattern.
    fn chart_dashed_line(
        &self,
        look: &ShapeLook,
        frame: Edges<Length>,
        (rgb, alpha, width): (Rgb, Opacity, Length),
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
        let Ok(drawn) = look.drawn_with_theme(theme, frame, None, Some((paint.color, width)), &[1])
        else {
            return Vec::new();
        };
        drawn
            .line
            .into_iter()
            .map(|item| paint.layered_item(item))
            .collect()
    }

    /// The width of a chart's text in the run properties `props`, the sum of its advances: for
    /// a text of Arabic or Hebrew letters in the faces that draw its pieces
    /// ([`Self::chart_text`]).
    fn text_width(&mut self, props: &RunProps, text: &str) -> Length {
        let counted = decisions::chart_boxes_on_dots(&self.context.quirks);
        if counted || order::holds_right_to_left(text) {
            return self
                .chart_text(props, text)
                .map_or(Length::ZERO, |shaped| shaped.width());
        }
        let mut glyphs = Vec::new();
        self.shaper.measure(props, text, &mut glyphs);
        glyphs.iter().map(|g| g.advance).sum()
    }

    /// The single line height of the chart's font at the size `size`.
    fn chart_line(&mut self, chart: &Columns, size: Length) -> Option<Length> {
        self.line_of(&chart_props(chart, size))
    }

    /// The line height of the face that `props` choose.
    fn line_of(&mut self, props: &RunProps) -> Option<Length> {
        let face = self.shaper.face(props, true)?;
        Some(self.shaper.faces().get(face)?.line_height())
    }

    /// The win line and the top of the category axis' font at the label size.
    fn label_lines(&mut self, chart: &Columns) -> Option<LabelLines> {
        self.lines_of(&category_props(chart, chart.label_size))
    }

    /// The win line and the top of the value axis' font at the value labels' size.
    fn value_lines(&mut self, chart: &Columns) -> Option<LabelLines> {
        self.lines_of(&chart_props(chart, chart.value_label_size))
    }

    /// The lines of the labels at the left of the plot area and below it, from the category
    /// labels' lines `category`: the value labels stand at the left and the category labels
    /// below, but for horizontal bars, whose category labels stand at the left. A deleted value
    /// axis, or one whose labels are none, has no labels at the left.
    fn plot_side_lines(&mut self, chart: &Columns, category: LabelLines) -> Option<SideLines> {
        let value = self.value_lines(chart)?;
        Some(if chart.group.is_horizontal_bars() {
            SideLines {
                left: Some(category),
                below: value,
                left_values: false,
            }
        } else {
            SideLines {
                left: (!chart.axis_forms.value_labels.absent()).then_some(value),
                below: self.category_row(chart, category)?,
                left_values: true,
            }
        })
    }

    /// The lines of the labels of the plot area whose category labels take their room by
    /// `below`: [`Self::unit_side_lines`] for the plot area of the unit ([`BelowLines::One`]),
    /// else [`Self::plot_side_lines`].
    fn side_lines_of(
        &mut self,
        chart: &Columns,
        category: LabelLines,
        below: BelowLines,
    ) -> Option<SideLines> {
        if below == BelowLines::One {
            self.unit_side_lines(chart, category)
        } else {
            self.plot_side_lines(chart, category)
        }
    }

    /// The lines of the labels of the plot area in which the target counts the units of a shown
    /// value axis, or of one whose labels are none ([`BelowLines::One`]): the value labels'
    /// lines stand at the left, also where the labels are none, and below in place of the
    /// category labels' band and part of the top. Horizontal bars and a deleted value axis keep
    /// the lines of the drawn plot area ([`Self::plot_side_lines`]).
    fn unit_side_lines(&mut self, chart: &Columns, category: LabelLines) -> Option<SideLines> {
        let drawn = self.plot_side_lines(chart, category)?;
        if chart.group.is_horizontal_bars() || chart.axis_forms.value_labels == ValueLabels::Deleted
        {
            return Some(drawn);
        }
        let value = self.value_lines(chart)?;
        Some(SideLines {
            left: Some(value),
            below: value,
            left_values: true,
        })
    }

    /// The win line and the top of the legend's face at the largest size of its surviving
    /// entries (`chart.legend_size` when no surviving `<c:legendEntry>` sets a larger `sz`).
    fn legend_lines(&mut self, chart: &Columns) -> Option<LabelLines> {
        let mut props = legend_props(chart);
        let max_size = legend::legend_entries(chart)
            .into_iter()
            .filter_map(|entry| entry.style.and_then(|s| s.size))
            .fold(chart.legend_size, Length::max);
        props.set_exact_size(max_size);
        self.lines_of(&props)
    }

    /// The win line and the top of the face that `props` choose.
    fn lines_of(&mut self, props: &RunProps) -> Option<LabelLines> {
        let device = self.device;
        let face = self.shaper.face(props, true)?;
        let face = self.shaper.faces().get(face)?;
        let (top, descent) = (face.win_top(), face.win_line() - face.win_top());
        let (top, descent) = if decisions::chart_boxes_on_dots(&self.context.quirks) {
            (labels::whole_units(top), labels::whole_units(descent))
        } else {
            (top, descent)
        };
        Some(LabelLines {
            size: face.size,
            line: top + descent,
            top,
            dot_top: device.snap(face.win_top()),
            single_top: face.ascent(),
            single_line: face.line_height(),
            taller_line: face.taller_line(),
        })
    }
}

/// Clamps `[start, end]` into `[min_start, max_end]`, shifting the interval first to preserve
/// its span and shrinking it only when the span exceeds `max_end - min_start`.
fn clamp_span(
    (mut start, mut end): (Length, Length),
    (min_start, max_end): (Length, Length),
) -> Option<(Length, Length)> {
    if max_end <= min_start {
        return None;
    }
    if end > max_end {
        let shift = end - max_end;
        start -= shift;
        end = max_end;
    }
    if start < min_start {
        let shift = min_start - start;
        start = min_start;
        end = (end + shift).min(max_end);
    }
    (end > start).then_some((start, end))
}

impl Layout<'_> {
    /// Resolves a manual [`LayoutBox`] of `c:plotArea` in `frame`. Axes with `xMode`/`yMode = edge`
    /// measure directly from `frame`'s edges; axes with `factor` offset the box's center relative
    /// to the midpoint of the available chart region (frame less title and legend room).
    pub(super) fn resolve_plot_box(
        &mut self,
        chart: &Columns,
        layout: LayoutBox,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if !layout.has_factor_pos() {
            return layout_edges(frame, layout);
        }
        let available = self.automatic_pie_plot(chart, frame)?;
        let horiz_mid = (available.left + available.right).div_toward_zero(2);
        let vert_mid = (available.top + available.bottom).div_toward_zero(2);
        resolve_layout_box(frame, (horiz_mid, vert_mid), layout)
    }

    /// The plot area of a manual layout: its resolved box is the plot area itself when `inner`.
    /// When `outer`, the box holds the plot area and its labels (or data table): at the left,
    /// [`CHART_LINES_OUTER_GAP`] plus the value labels' region (or `CHART_DATA_TABLE_MANUAL_LEFT`
    /// plus the data table's capped stub when wider); at the top, half a line for the highest
    /// value label; at the bottom, either the data table's total height or
    /// [`CHART_LINES_OUTER_GAP`] plus the category label band.
    fn manual_plot(
        &mut self,
        chart: &Columns,
        layout: PlotLayout,
        frame: Edges<Length>,
        (labels, labels_below): (Length, bool),
        sides: SideLines,
    ) -> Option<Edges<Length>> {
        let layout_box = self.resolve_plot_box(chart, layout.edges, frame)?;
        if layout.inner {
            return Some(layout_box);
        }
        if let Some(table) = chart.data_table.as_deref() {
            let stub_cap = (layout_box.left - frame.left).max(Length::ZERO);
            let base = self.data_table_metrics_capped(chart, table, None, Some(stub_cap))?;
            let left = (layout_box.left + CHART_LINES_OUTER_GAP + labels)
                .max(layout_box.left + CHART_DATA_TABLE_MANUAL_LEFT + base.stub_width);
            let metrics = self.data_table_metrics_capped(
                chart,
                table,
                Some((left, layout_box.right)),
                Some(stub_cap),
            )?;
            return Some(Edges {
                left,
                top: layout_box.top + sides.left_half_line(),
                right: layout_box.right,
                bottom: layout_box.bottom - metrics.total_height,
            });
        }
        let below = sides.below;
        let top = if chart.group.is_horizontal_bars() {
            layout_box.top
        } else {
            layout_box.top + sides.left_half_line()
        };
        let right = if labels_below {
            layout_box.right - self.manual_outer_right_inset(chart, below)
        } else {
            layout_box.right
        };
        let bottom = if labels_below {
            layout_box.bottom - (CHART_LINES_OUTER_GAP + below.band() + below.top_part())
        } else {
            layout_box.bottom
        };
        Some(Edges {
            left: layout_box.left + CHART_LINES_OUTER_GAP + labels,
            top,
            right,
            bottom,
        })
    }

    /// Right-edge inset of a manual `outer` plot box when a bottom-axis label centers on
    /// `plot.right`: half a line for horizontal bars (where `trim_horizontal_value_overhang` also
    /// subtracts half the last value label), or half a line plus half the last category label for
    /// `midCat` area/line charts.
    fn manual_outer_right_inset(&mut self, chart: &Columns, below: LabelLines) -> Length {
        let half_line = below.line.div_toward_zero(2);
        if chart.group.is_horizontal_bars() {
            return half_line;
        }
        let reversed = chart.axis_forms.is_reversed();
        let cat_count = chart.category_names.as_ref().map_or(0, Vec::len);
        if chart.category_cross().right_mid(reversed) && cat_count > 0 {
            let right_idx = if reversed { 0 } else { cat_count - 1 };
            let overhang = chart
                .category_names
                .as_ref()
                .and_then(|names| names.get(right_idx))
                .map_or(Length::ZERO, |name| {
                    let props = category_props(chart, chart.label_size);
                    self.text_width(&props, name).div_toward_zero(2)
                });
            return overhang + half_line;
        }
        Length::ZERO
    }
}

/// One, the whole of a frame's width or height in a manual layout.
pub(super) const ONE: Decimal = Decimal {
    digits: 1,
    exponent: 0,
};

/// Resolves one axis (`(start, end)`) of a manual layout given the frame span
/// `(frame_start, frame_len)`, the element's automatic center `auto_center`, and the axis's
/// position and size values and modes.
pub(super) fn resolve_axis_span(
    (frame_start, frame_len): (Length, Length),
    auto_center: Length,
    (pos, pos_mode): (Decimal, LayoutMode),
    (size, size_mode): (Decimal, LayoutMode),
) -> Option<(Length, Length)> {
    match (pos_mode, size_mode) {
        (LayoutMode::Edge, LayoutMode::Factor) => {
            let start = frame_start + share(frame_len, pos, ONE)?;
            Some((start, start + share(frame_len, size, ONE)?))
        }
        (LayoutMode::Edge, LayoutMode::Edge) => {
            let start = frame_start + share(frame_len, pos, ONE)?;
            let end = frame_start + share(frame_len, size, ONE)?;
            (end > start).then_some((start, end))
        }
        (LayoutMode::Factor, LayoutMode::Factor) => {
            let center = auto_center + share(frame_len, pos, ONE)?;
            let span = share(frame_len, size, ONE)?;
            let start = center - span.div_toward_zero(2);
            let end = start + span;
            (end > start).then_some((start, end))
        }
        (LayoutMode::Factor, LayoutMode::Edge) => {
            let center = auto_center + share(frame_len, pos, ONE)?;
            let end = frame_start + share(frame_len, size, ONE)?;
            let start = center.checked_mul(2)? - end;
            (end > start).then_some((start, end))
        }
    }
}

/// Resolves a manual [`LayoutBox`] in `frame` using `auto_center` for any axis in `factor`
/// position mode.
pub(super) fn resolve_layout_box(
    frame: Edges<Length>,
    (horiz_mid, vert_mid): (Length, Length),
    layout: LayoutBox,
) -> Option<Edges<Length>> {
    let (left, right) = resolve_axis_span(
        (frame.left, frame.right - frame.left),
        horiz_mid,
        (layout.x, layout.modes[0]),
        (layout.w, layout.size_modes[0]),
    )?;
    let (top, bottom) = resolve_axis_span(
        (frame.top, frame.bottom - frame.top),
        vert_mid,
        (layout.y, layout.modes[1]),
        (layout.h, layout.size_modes[1]),
    )?;
    Some(Edges {
        left,
        top,
        right,
        bottom,
    })
}

/// The box of a manual layout whose `x` and `y` are in `edge` mode (with either `factor` or
/// `edge` size modes) in `frame`.
fn layout_edges(frame: Edges<Length>, layout: LayoutBox) -> Option<Edges<Length>> {
    let center = (
        (frame.left + frame.right).div_toward_zero(2),
        (frame.top + frame.bottom).div_toward_zero(2),
    );
    resolve_layout_box(frame, center, layout)
}

/// The corner of a manual layout in the edge mode in the frame `frame`: its left and its top
/// are `x` and `y` parts of the frame's width and height from its top left corner.
fn layout_corner(frame: Edges<Length>, corner: LayoutCorner) -> Option<(Length, Length)> {
    Some((
        frame.left + share(frame.right - frame.left, corner.x, ONE)?,
        frame.top + share(frame.bottom - frame.top, corner.y, ONE)?,
    ))
}

/// The run properties of the legend's names: the chart's text at the legend's size, bold,
/// italic and in capitals as the legend's text properties say ([`crate::chart::LegendText`]).
fn legend_props(chart: &Columns) -> RunProps {
    let (caps, small_caps, small_caps_form) = chart.legend_text.caps.run_caps();
    RunProps {
        font_ascii: Some(chart.legend_font.clone()),
        font_hansi: Some(chart.legend_font.clone()),
        font_cs: chart.legend_complex_font.clone().map(Box::new),
        bold: chart.legend_text.bold.then_some(true),
        italic: chart.legend_text.italic.then_some(true),
        caps,
        small_caps,
        small_caps_form,
        ..chart_props(chart, chart.legend_size)
    }
}

/// Run properties for a single legend entry, applying any per-entry `<c:legendEntry><c:txPr>`
/// overrides on top of [`legend_props`].
pub(super) fn legend_entry_props(
    chart: &Columns,
    style: Option<&crate::chart::LegendEntryStyle>,
) -> RunProps {
    let mut props = legend_props(chart);
    let Some(style) = style else {
        return props;
    };
    if let Some(size) = style.size {
        props.set_exact_size(size);
    }
    if let Some(bold) = style.bold {
        props.bold = bold.then_some(true);
    }
    if let Some(italic) = style.italic {
        props.italic = italic.then_some(true);
    }
    if let Some(caps) = style.caps {
        (props.caps, props.small_caps, props.small_caps_form) = caps.run_caps();
    }
    if let Some(font) = &style.font {
        props.font_ascii = Some(font.clone());
        props.font_hansi = Some(font.clone());
    }
    props
}

/// The run properties of the value axis' text at the size `size`.
fn chart_props(chart: &Columns, size: Length) -> RunProps {
    styled_props(&chart.font, size, chart.axis_styles.value)
}

/// The run properties of the category axis' (or scatter x-axis') text at the size `size`,
/// with the face of its complex script text.
fn category_props(chart: &Columns, size: Length) -> RunProps {
    RunProps {
        font_cs: chart.category_complex_font.clone().map(Box::new),
        ..styled_props(chart.category_font(), size, chart.axis_styles.category)
    }
}

/// The looks of the text of `chart` with the texts that the layout measures in each, for the
/// scan of the fonts that a document needs: `visit` takes each look with a line of text that
/// the layout measures in it, a line in the look of each of its pieces ([`labels::text_pieces`]
/// with `theme`), or with `None` for a look of which the layout takes the lines. The texts are
/// the chart's own, its titles, its category, series and legend names and the literal parts of
/// its labels, and its values in the number formats of its labels; the layout writes the
/// numbers of its axes in the same formats, so in the same characters.
pub(crate) fn chart_text_looks(
    chart: &Columns,
    theme: &Theme,
    visit: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    let mut each = |props: &RunProps, text: Option<&str>| match text {
        Some(text) => piece_looks(theme, (props, text), visit),
        None => visit(props, None),
    };
    title_looks(chart, &mut each);
    let values: Vec<Decimal> = (chart.series.iter())
        .flat_map(|series| series.values.iter().flatten().copied())
        .collect();
    value_axis_looks(chart, &values, &mut each);
    category_looks(chart, &values, &mut each);
    legend_looks(chart, &mut each);
    if let Some(table) = chart.data_table.as_deref() {
        data_table::data_table_looks(chart, table, &mut each);
    }
    labels::data_label_looks(chart, &mut each);
}

/// Gives `visit` each line of `text` in the look of each of its pieces in `props`
/// ([`labels::text_pieces`]), for [`chart_text_looks`].
fn piece_looks(
    theme: &Theme,
    (props, text): (&RunProps, &str),
    visit: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    for line in text.split('\n').map(|line| line.trim_end_matches('\r')) {
        let pieces = labels::text_pieces(theme, props, line);
        for piece in pieces.iter().filter(|piece| !piece.text.is_empty()) {
            visit(&piece.props, Some(&piece.text));
        }
    }
}

/// The looks of the chart's title and of its axes' titles with their texts, for
/// [`chart_text_looks`]: the title's text ([`title::title_text_looks`]), and the lines by which
/// a title that is no overlay takes its room, of its own font in a pie or a doughnut and of the
/// chart's font in regular above another chart's legend and plot area.
fn title_looks(chart: &Columns, each: &mut dyn FnMut(&RunProps, Option<&str>)) {
    if let Some(title) = &chart.title {
        if !title.overlay {
            let line = if matches!(
                chart.group,
                ChartGroup::Pie { .. }
                    | ChartGroup::Doughnut { .. }
                    | ChartGroup::OfPie(_)
                    | ChartGroup::Radar(_)
            ) {
                RunProps {
                    font_ascii: Some(title.font.clone()),
                    font_hansi: Some(title.font.clone()),
                    ..RunProps::of_size(title.size)
                }
            } else {
                styled_props(
                    &chart.font,
                    Length::ZERO,
                    crate::chart::AxisTextStyle::default(),
                )
            };
            each(&line, None);
        }
        if let Some(text) = &title.text {
            title::title_text_looks(text, &title.font, title.size, each);
        }
    }
    if let AxisTitles::Drawn { value, category } = &chart.axis_titles {
        for axis_title in [value, category].into_iter().flatten() {
            title::axis_title_looks(axis_title, each);
        }
    }
}

/// The looks of the labels, titles and units of the value axes with their texts, for
/// [`chart_text_looks`]: the values `values` in the number format of each axis, and the line of
/// the chart's text's font, by which a deleted value axis takes its room.
fn value_axis_looks(
    chart: &Columns,
    values: &[Decimal],
    each: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    if let Some(sec) = chart.secondary_axis.as_deref() {
        let props = styled_props(&sec.font, sec.label_size, sec.style);
        written_looks((&props, &sec.format), values, each);
        for title in [sec.title.as_ref(), sec.unit_label.as_deref()]
            .into_iter()
            .flatten()
        {
            title::axis_title_looks(title, each);
        }
    }
    if let Some(unit) = chart.unit_label.as_deref() {
        title::axis_title_looks(unit, each);
    }
    let value_props = chart_props(chart, chart.value_label_size);
    match &chart.value_format {
        Some(format) => written_looks((&value_props, format), values, each),
        None => each(&value_props, None),
    }
    if chart.axis_forms.value_labels == ValueLabels::Deleted {
        let plain = crate::chart::AxisTextStyle::default();
        each(
            &styled_props(&chart.text_font, chart.text_size, plain),
            None,
        );
    }
}

/// The looks of the legend's names with their texts, for [`chart_text_looks`]: the legend's
/// line and each entry's name in its own look; a category without a name lists its key alone,
/// which the layout measures as a zero.
fn legend_looks(chart: &Columns, each: &mut dyn FnMut(&RunProps, Option<&str>)) {
    if chart.legend.is_none() {
        return;
    }
    each(&legend_props(chart), None);
    for entry in legend::legend_entries(chart) {
        let name = entry.name.as_deref().filter(|name| !name.is_empty());
        each(
            &legend_entry_props(chart, entry.style),
            Some(name.unwrap_or("0")),
        );
    }
}

/// The look of the category axis' (or scatter x-axis') labels with their texts, for
/// [`chart_text_looks`]: the category names, or their numbers, the names of every level of a
/// multi-level axis, and the x values `values` in all their digits.
fn category_looks(
    chart: &Columns,
    values: &[Decimal],
    each: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    let props = category_props(chart, chart.label_size);
    written_looks((&props, &LabelFormat::all_digits()), values, each);
    each(&props, Some("0"));
    match &chart.category_names {
        Some(names) => names
            .iter()
            .for_each(|name| each(&props, Some(name.as_str()))),
        None => (1..=chart.categories).for_each(|number| each(&props, Some(&number.to_string()))),
    }
    let levels = chart
        .category_levels
        .iter()
        .flat_map(|levels| &levels.levels);
    for name in levels.flatten().flatten() {
        each(&props, Some(name.as_str()));
    }
}

/// The look `props` with the values `values` written in the number format `format`, for
/// [`chart_text_looks`].
fn written_looks(
    (props, format): (&RunProps, &LabelFormat),
    values: &[Decimal],
    each: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    each(props, None);
    for &value in values {
        if let Some((text, _)) = labels::written_plain_text(format, value) {
            each(props, Some(&text));
        }
    }
}

/// The number format, the font, the size and the style of the labels of a value axis.
type ValueLabelLook<'a> = (
    &'a LabelFormat,
    &'a crate::props::FontRef,
    Length,
    crate::chart::AxisTextStyle,
);

/// The look of the value labels of `chart`, or `None` when the target does not write its format.
fn value_label_look(chart: &Columns) -> Option<ValueLabelLook<'_>> {
    let format = chart.value_format.as_ref()?;
    let style = chart.axis_styles.value;
    Some((format, &chart.font, chart.value_label_size, style))
}

/// Run properties with `font`, the size `size`, and axis emphasis and capitals `style`.
fn styled_props(
    font: &crate::props::FontRef,
    size: Length,
    style: crate::chart::AxisTextStyle,
) -> RunProps {
    let (caps, small_caps, small_caps_form) = style.caps.run_caps();
    RunProps {
        font_ascii: Some(font.clone()),
        font_hansi: Some(font.clone()),
        bold: style.bold.then_some(true),
        italic: style.italic.then_some(true),
        caps,
        small_caps,
        small_caps_form,
        ..RunProps::of_size(size)
    }
}

/// Endpoints `(start, end)` of an axis tick mark of `form` and one-sided length `length` on an
/// axis line at `axis`, where `outward_positive` is `true` when the outside of the plot area lies
/// in the `+` coordinate direction (right or down) and `false` when it lies in the `-` direction
/// (left or up). `TickMark::Cross` spans `length` on both sides (`2 * length` total).
/// Boundary offsets along `run` where category major ticks stand (every band edge, or the
/// stepped boundary indices of `chart.date_major_ticks` for a stepped `<c:dateAx>`).
pub(super) fn category_tick_offsets(
    chart: &Columns,
    run: Length,
    count: i64,
    cross: crate::chart::CategoryCross,
) -> Vec<Length> {
    if cross.start_mid != cross.end_mid {
        return (0..count)
            .filter_map(|edge| areas::category_offset(run, count, edge, cross))
            .collect();
    }
    let steps = if cross.both_mid() {
        (count - 1).max(1)
    } else {
        count
    };
    if chart.date_major_ticks.is_empty() {
        let start = i64::try_from(chart.backward_categories)
            .unwrap_or(0)
            .min(steps);
        return (start..=steps)
            .filter_map(|edge| Some(run.checked_mul(edge)?.div_toward_zero(steps)))
            .collect();
    }
    chart
        .date_major_ticks
        .iter()
        .filter_map(|&edge| {
            let edge = i64::try_from(edge).ok()?;
            (edge <= steps)
                .then(|| run.checked_mul(edge))??
                .div_toward_zero(steps)
                .into()
        })
        .collect()
}

pub(super) fn tick_span(
    form: TickMark,
    axis: Length,
    length: Length,
    outward_positive: bool,
) -> Option<(Length, Length)> {
    match form {
        TickMark::None => None,
        TickMark::Cross => Some((axis - length, axis + length)),
        TickMark::Outside => Some(if outward_positive {
            (axis, axis + length)
        } else {
            (axis - length, axis)
        }),
        TickMark::Inside => Some(if outward_positive {
            (axis - length, axis)
        } else {
            (axis, axis + length)
        }),
    }
}

mod areas;
mod axis_title;
mod bar_box;
mod bars;
mod best_fit;
mod bubble;
mod categories;
mod columns_3d;
mod data_table;
mod downward;
mod error_bars;
mod inverted;
mod labels;
mod leaders;
mod legend;
mod legend_wraps;
mod of_pie;
mod order;
mod pie;
mod radar;
mod scatter;
mod smooth;
mod steps;
mod surface_3d;
#[cfg(test)]
mod tests;
mod title;
mod trendline_math;
mod trendlines;
mod wrap;

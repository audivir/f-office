//! 2-D bubble chart layout and painting (`ChartGroup::Bubble`): padded automatic axis bounds,
//! frame-derived maximum bubble radius (`CHART_BUBBLE_DIAMETER_SHARE` & `CHART_BUBBLE_FRAME_INSET`),
//! circle painting for positive and hollow negative bubbles, and bubble data labels.

use f_office_drawingml::shape::ShapeLook;
use f_office_paint::{Item, Point, Rgb};
use f_office_units::scale::PERCENT;
use f_office_units::{Edges, Length};

use super::labels::{LabelPoint, line_data_label_place, resolve_point_label};
use super::leaders::LabelLeader;
use super::trendline_math::Fixed;
use super::{MarkerPaint, ValueAxis, circle_items, pattern_item};
use crate::chart::{
    BarPointFill, BubbleGroup, BubbleSizeRepresents, Columns, Decimal, LegendPlace, SeriesFill,
    SeriesLabels, all_digits,
};
use crate::fields_eval::mul_div_u128_round_half_away;
use crate::layout::Layout;
use crate::layout::decisions::{self, SolidPaint};
use crate::params::{
    CHART_BUBBLE_DIAMETER_SHARE, CHART_BUBBLE_FRAME_INSET, CHART_BUBBLE_NEG_OUTLINE_WIDTH,
    CHART_DATA_LABEL_GAP, CHART_LINE_DATA_LABEL_MARKER_MIN, CHART_PLOT_RIGHT,
};

/// Pads bubble axis bounds `(axis.low, axis.high)` outward in whole `axis.unit` steps (without
/// changing `axis.unit`) so `[low, high]` covers `[min - pad, max + pad]` where
/// `pad = (3 / 20) * (bubble_scale / 100) * (max(0, max) - min(0, min))`, respecting explicit
/// `set.min` and `set.max`.
pub(super) fn extend_bubble_axis(
    axis: &mut ValueAxis,
    values: impl Iterator<Item = Decimal>,
    set: crate::chart::SetScale,
    bubble_scale: u32,
) {
    let Some((lo, hi)) = values.filter_map(Fixed::from_decimal).fold(
        None,
        |acc: Option<(Fixed, Fixed)>, v| match acc {
            Some((a, b)) => Some((a.min(v), b.max(v))),
            None => Some((v, v)),
        },
    ) else {
        return;
    };
    let Some(pad) = bubble_axis_pad(lo, hi, bubble_scale) else {
        return;
    };
    let need_low = lo.sub(pad).and_then(Fixed::to_decimal);
    let need_high = hi.add(pad).and_then(Fixed::to_decimal);
    let neg_unit = Decimal {
        digits: -axis.unit.digits,
        exponent: axis.unit.exponent,
    };
    if set.min.is_none()
        && let Some(target_low) = need_low
    {
        while axis.low > target_low && axis.steps < crate::params::CHART_AXIS_STEP_LIMIT {
            let Some(next) = super::sum(axis.low, neg_unit) else {
                break;
            };
            axis.low = next;
            axis.steps += 1;
        }
    }
    if set.max.is_none()
        && let Some(target_high) = need_high
    {
        while axis.high < target_high && axis.steps < crate::params::CHART_AXIS_STEP_LIMIT {
            let Some(next) = super::sum(axis.high, axis.unit) else {
                break;
            };
            axis.high = next;
            axis.steps += 1;
        }
    }
    axis.crossing = Decimal::ZERO.clamp(axis.low, axis.high);
}

fn bubble_axis_pad(lo: Fixed, hi: Fixed, bubble_scale: u32) -> Option<Fixed> {
    if bubble_scale == 0 {
        return None;
    }
    let span = hi.max(Fixed::ZERO).sub(lo.min(Fixed::ZERO))?;
    if span <= Fixed::ZERO {
        return None;
    }
    let num = Fixed::from_i64(CHART_BUBBLE_DIAMETER_SHARE.0 * i64::from(bubble_scale))?;
    let den = Fixed::from_i64(2 * CHART_BUBBLE_DIAMETER_SHARE.1 * PERCENT)?;
    span.mul(num)?.div(den)
}

/// Largest `|size|` across all visible points in `bubble` (respecting `show_neg_bubbles`).
pub(super) fn max_bubble_size(chart: &Columns, bubble: &BubbleGroup) -> Option<Fixed> {
    let mut best = Fixed::ZERO;
    for (ser, sizes) in chart.series.iter().zip(&bubble.sizes) {
        for (y, size) in ser.values.iter().zip(sizes) {
            let (Some(_), Some(sz)) = (*y, *size) else {
                continue;
            };
            let Some(v) = Fixed::from_decimal(sz) else {
                continue;
            };
            if v > Fixed::ZERO || (v < Fixed::ZERO && bubble.show_neg_bubbles) {
                best = best.max(v.abs());
            }
        }
    }
    (best > Fixed::ZERO).then_some(best)
}

/// Radius of a bubble with raw `size` given maximum radius `r_max` and global `max_size`.
pub(super) fn bubble_radius(
    r_max: Length,
    size: Decimal,
    max_size: Fixed,
    represents: BubbleSizeRepresents,
    show_neg: bool,
) -> Option<Length> {
    let v = Fixed::from_decimal(size)?;
    if v == Fixed::ZERO || (v < Fixed::ZERO && !show_neg) || max_size <= Fixed::ZERO {
        return None;
    }
    let ratio = v.abs().div(max_size)?.clamp(Fixed::ZERO, Fixed::ONE);
    let share = match represents {
        BubbleSizeRepresents::Area => ratio.sqrt()?,
        BubbleSizeRepresents::Width => ratio,
    };
    let base = u128::try_from(r_max.units()).ok()?;
    let units = mul_div_u128_round_half_away(
        base,
        share.raw().unsigned_abs(),
        Fixed::ONE.raw().unsigned_abs(),
    )?;
    (units > 0)
        .then(|| i64::try_from(units).ok().map(Length::from_units))
        .flatten()
}

impl Layout<'_> {
    /// Maximum bubble radius (`R_max`) for `chart` in `frame`:
    /// `base = min(avail_w, avail_h)`, `f = (3/10) * (bubble_scale / 100)`,
    /// `R_max = (base / 2) * f / (1 + f)`.
    pub(super) fn bubble_max_radius(
        &mut self,
        chart: &Columns,
        bubble_scale: u32,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if bubble_scale == 0 {
            return None;
        }
        let lines = self.label_lines(chart)?;
        let value_lines = self.value_lines(chart)?;
        let sides = super::SideLines {
            left: (!chart.axis_forms.value_labels.absent()).then_some(value_lines),
            below: lines,
        };
        let avail_w = frame.width() - CHART_BUBBLE_FRAME_INSET;
        let mut avail_h = frame.height() - CHART_BUBBLE_FRAME_INSET;
        let title_room = self.title_room(chart, sides, frame)?;
        let bare_top = CHART_PLOT_RIGHT.max(sides.left_half_line());
        let title_extra = (title_room - bare_top).max(Length::ZERO);
        avail_h -= title_extra;
        let (legend_w, legend_h) = self.bubble_legend_inset(chart, frame)?;
        let base = (avail_w - legend_w).min(avail_h - legend_h);
        if base <= Length::ZERO {
            return None;
        }
        let num = u128::try_from(CHART_BUBBLE_DIAMETER_SHARE.0).ok()? * u128::from(bubble_scale);
        let den =
            u128::try_from(CHART_BUBBLE_DIAMETER_SHARE.1).ok()? * u128::try_from(PERCENT).ok()?;
        let units =
            mul_div_u128_round_half_away(u128::try_from(base.units()).ok()?, num, 2 * (den + num))?;
        (units > 0)
            .then(|| i64::try_from(units).ok().map(Length::from_units))
            .flatten()
    }

    fn bubble_legend_inset(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Length, Length)> {
        if !chart.legend_reserves_room() {
            return Some((Length::ZERO, Length::ZERO));
        }
        let Some(place) = chart.legend else {
            return Some((Length::ZERO, Length::ZERO));
        };
        let legend = self.legend_lines(chart)?;
        let inset = match place {
            LegendPlace::Bottom | LegendPlace::Top => (
                Length::ZERO,
                self.horizontal_legend_room(chart, legend, frame)?,
            ),
            LegendPlace::Left | LegendPlace::Right => {
                (self.side_legend(chart, legend)?, Length::ZERO)
            }
            LegendPlace::TopRight => {
                let (top_r, bot_p) = self.top_right_legend_room(chart, legend)?;
                (self.side_legend(chart, legend)?, top_r + bot_p)
            }
        };
        Some(inset)
    }

    /// Paints all bubbles of `bubble` in series order inside `plot`.
    pub(super) fn bubbles(
        &mut self,
        chart: &Columns,
        bubble: &BubbleGroup,
        (axis, x_axis): (&ValueAxis, &ValueAxis),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let Some(max_size) = max_bubble_size(chart, bubble) else {
            return Some(Vec::new());
        };
        let Some(r_max) = self.bubble_max_radius(chart, bubble.bubble_scale, frame) else {
            return Some(Vec::new());
        };
        let theme = &self.shaper.theme().shapes;
        let mut items = Vec::new();
        for (ser_idx, one) in chart.series.iter().enumerate() {
            let (Some(xs), Some(sizes)) = (bubble.x_values.get(ser_idx), bubble.sizes.get(ser_idx))
            else {
                continue;
            };
            let outline = bubble
                .outlines
                .get(ser_idx)
                .and_then(Option::as_ref)
                .and_then(|look| bubble_outline_edge(look, theme, &self.context.quirks));
            for (pt_idx, ((&x_val, &y_opt), &sz_opt)) in
                xs.iter().zip(&one.values).zip(sizes).enumerate()
            {
                let (Some(y_val), Some(sz_val)) = (y_opt, sz_opt) else {
                    continue;
                };
                let Some(radius) = bubble_radius(
                    r_max,
                    sz_val,
                    max_size,
                    bubble.size_represents,
                    bubble.show_neg_bubbles,
                ) else {
                    continue;
                };
                let cx = x_axis.along_unclamped((plot.left, plot.right), x_val)?;
                let cy = axis.along_unclamped((plot.bottom, plot.top), y_val)?;
                let center = Point { x: cx, y: cy };
                if sz_val.digits.is_negative() {
                    let neg_edge = (
                        SolidPaint::opaque(Rgb::BLACK),
                        CHART_BUBBLE_NEG_OUTLINE_WIDTH.div_toward_zero(2),
                    );
                    items.extend(circle_items(
                        center,
                        radius,
                        MarkerPaint::Solid(SolidPaint::opaque(Rgb::WHITE)),
                        Some(neg_edge),
                    ));
                } else {
                    paint_positive_bubble(
                        &one.fill,
                        pt_idx,
                        (center, radius, outline),
                        (theme, &self.context.quirks),
                        &mut items,
                    );
                }
            }
        }
        Some(items)
    }

    /// Data labels for a 2-D bubble chart (`ChartGroup::Bubble`).
    pub(super) fn bubble_data_labels(
        &mut self,
        chart: &Columns,
        bubble: &BubbleGroup,
        (axis, x_axis): (&ValueAxis, &ValueAxis),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let Some(max_size) = max_bubble_size(chart, bubble) else {
            return Some(Vec::new());
        };
        let Some(r_max) = self.bubble_max_radius(chart, bubble.bubble_scale, frame) else {
            return Some(Vec::new());
        };
        let base_gap = CHART_LINE_DATA_LABEL_MARKER_MIN.div_toward_zero(2) + CHART_DATA_LABEL_GAP;
        let mut items = Vec::new();
        for (ser_idx, one) in chart.series.iter().enumerate() {
            let SeriesLabels::Values(series_labels) = &one.labels else {
                continue;
            };
            let (Some(xs), Some(sizes)) = (bubble.x_values.get(ser_idx), bubble.sizes.get(ser_idx))
            else {
                continue;
            };
            for (pt_idx, ((&x_val, &y_opt), &sz_opt)) in
                xs.iter().zip(&one.values).zip(sizes).enumerate()
            {
                let (Some(y_val), Some(sz_val)) = (y_opt, sz_opt) else {
                    continue;
                };
                let Some(radius) = bubble_radius(
                    r_max,
                    sz_val,
                    max_size,
                    bubble.size_represents,
                    bubble.show_neg_bubbles,
                ) else {
                    continue;
                };
                let Some((labels, rich_lines, layout)) = resolve_point_label(series_labels, pt_idx)
                else {
                    continue;
                };
                let cx = x_axis.along_unclamped((plot.left, plot.right), x_val)?;
                let cy = axis.along_unclamped((plot.bottom, plot.top), y_val)?;
                let x_text = all_digits(x_val);
                let point = LabelPoint {
                    series_name: one.name.as_deref(),
                    category_name: Some(x_text.as_str()),
                    category_index: pt_idx,
                    value: y_val,
                    bubble_size: Some(sz_val),
                    percent: None,
                    rich_lines,
                };
                let leader = series_labels
                    .leader_lines
                    .as_ref()
                    .map(|lines| LabelLeader {
                        lines,
                        start: Point { x: cx, y: cy },
                        bar: None,
                    });
                let clearance = radius + base_gap;
                self.push_resolved_label(
                    &mut items,
                    (labels, &point, None),
                    (layout, frame, leader),
                    |extent, lines| {
                        line_data_label_place(
                            (cx, cy),
                            (labels.position, labels.turn, clearance),
                            extent,
                            (labels.insets, lines),
                        )
                    },
                )?;
            }
        }
        Some(items)
    }
}

fn bubble_outline_edge(
    look: &ShapeLook,
    theme: &f_office_drawingml::theme::ShapeTheme,
    quirks: &crate::quirks::Quirks,
) -> Option<(SolidPaint, Length)> {
    let (rgb, opacity, width) = look.line(theme)?;
    let paint = decisions::translucent_paint(quirks, (rgb, opacity));
    (width > Length::ZERO).then(|| (paint, width.div_toward_zero(2)))
}

fn push_bubble_ring(
    center: Point,
    radius: Length,
    edge: Option<(SolidPaint, Length)>,
    items: &mut Vec<Item>,
) {
    let Some((paint, hw)) = edge else {
        return;
    };
    let mut ring = super::stroke::disc(center, radius + hw).to_vec();
    ring.extend(super::stroke::disc(center, radius - hw));
    items.push(paint.layered_item(Item::Path(f_office_paint::PathItem {
        commands: ring,
        color: paint.color,
        fill_rule: f_office_paint::FillRule::EvenOdd,
    })));
}

fn paint_positive_bubble(
    fill: &SeriesFill,
    pt_idx: usize,
    (center, radius, outline): (Point, Length, Option<(SolidPaint, Length)>),
    (theme, quirks): (
        &f_office_drawingml::theme::ShapeTheme,
        &crate::quirks::Quirks,
    ),
    items: &mut Vec<Item>,
) {
    let paint_solid = |color: &f_office_drawingml::color::DrawColor, out: &mut Vec<Item>| {
        if let Some(ra) = color.resolve(&theme.colors) {
            let paint = decisions::translucent_paint(quirks, ra);
            out.extend(circle_items(
                center,
                radius,
                MarkerPaint::Solid(paint),
                outline,
            ));
        }
    };
    let paint_pat = |pattern: &f_office_drawingml::pattern::PatternFill, out: &mut Vec<Item>| {
        let cmds = super::stroke::disc(center, radius).to_vec();
        out.extend(pattern_item(cmds, pattern, theme));
        push_bubble_ring(center, radius, outline, out);
    };
    match fill {
        SeriesFill::Color(color) => paint_solid(color, items),
        SeriesFill::Gradient(gradient) => items.extend(circle_items(
            center,
            radius,
            MarkerPaint::Gradient(gradient, &theme.colors),
            outline,
        )),
        SeriesFill::Pattern(pattern) => paint_pat(pattern, items),
        SeriesFill::Points(colors) => {
            if let Some(color) = colors.get(pt_idx) {
                paint_solid(color, items);
            }
        }
        SeriesFill::BarPoints { points, .. } => match points.get(pt_idx) {
            Some(BarPointFill::Color(color)) => paint_solid(color, items),
            Some(BarPointFill::Pattern(pattern)) => paint_pat(pattern, items),
            Some(BarPointFill::None) | None => push_bubble_ring(center, radius, outline, items),
        },
        SeriesFill::None => push_bubble_ring(center, radius, outline, items),
    }
}

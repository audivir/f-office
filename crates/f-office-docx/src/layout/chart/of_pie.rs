//! Pie-of-pie and bar-of-pie layout (`ChartGroup::OfPie`, ECMA-376 Part 1, 21.2.2.126).
//!
//! Splits the single series into primary slices plus an aggregated "Other" slice centered at
//! 3 o'clock (`0°`), places the split-off points in a secondary pie (`OfPieType::Pie`) or stacked
//! vertical bar (`OfPieType::Bar`) to the right, and optionally draws two `<c:serLines>`
//! connectors behind both shapes.

use f_office_drawingml::color::SchemeColors;
use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_paint::{FillRule, Item, PathCommand, Point, stroke};
use f_office_units::fixed;
use f_office_units::scale::{DEGREE, FULL_TURN, PERCENT, TENTHS};
use f_office_units::{Edges, Length};

use super::best_fit::best_fit;
use super::labels::{LabelPoint, category_name_at, format_label_parts, resolve_point_label};
use super::pie::{SlicePaint, inside_labels_radius, pie_slices, slice_percents};
use super::{DrawnParts, UnitParts, path, push_box_border, push_box_fill};
use crate::chart::{
    Columns, DataLabelText, Decimal, OfPieGroup, OfPieSplit, OfPieType, PlotPlace, Series,
    SeriesLabels,
};
use crate::layout::Layout;
use crate::layout::decisions::{self, SliceStroke};
use crate::params::{
    CHART_DATA_LABEL_INSETS, CHART_OF_PIE_AUTO_SPLIT_DIVISOR, CHART_OF_PIE_INSIDE_LABEL_RADIUS,
    CHART_PIE_OUTSIDE_LABEL_SHARE, CHART_PLOT_RIGHT,
};

/// Point indices partitioned between the primary pie and the secondary pie or bar.
struct SplitIndices {
    primary: Vec<usize>,
    secondary: Vec<usize>,
}

/// Geometry of the secondary pie (`center`, `radius`) or secondary stacked bar (`left, top, w, h`).
#[derive(Clone, Copy)]
enum SecondaryGeom {
    Pie { center: Point, radius: Length },
    Bar(Edges<Length>),
}

/// Scales all `Decimal` magnitudes to one common integer scale `(mags, total, min_exp)`.
fn scaled_mags(values: &[Option<Decimal>]) -> Option<(Vec<i128>, i128, i32)> {
    let min_exp = values
        .iter()
        .flatten()
        .map(|d| d.exponent)
        .min()
        .unwrap_or(0);
    let mut mags = Vec::with_capacity(values.len());
    let mut total = 0_i128;
    for v in values {
        let mag = match *v {
            Some(d) => scale_decimal(d, min_exp)?.unsigned_abs().cast_signed(),
            None => 0,
        };
        mags.push(mag);
        total = total.checked_add(mag)?;
    }
    Some((mags, total, min_exp))
}

fn scale_decimal(d: Decimal, target_exp: i32) -> Option<i128> {
    let diff = d.exponent.checked_sub(target_exp)?;
    let factor = i128::from(TENTHS).checked_pow(u32::try_from(diff).ok()?)?;
    i128::from(d.digits).checked_mul(factor)
}

/// Compares `|d|` with `threshold` (`|d| < threshold`) using exact integer scaling.
fn mag_less_than(d: Option<Decimal>, threshold: Decimal) -> bool {
    let mag = d.map_or(Decimal::ZERO, |v| Decimal {
        digits: v.digits.saturating_abs(),
        exponent: v.exponent,
    });
    let min_exp = mag.exponent.min(threshold.exponent);
    match (
        scale_decimal(mag, min_exp),
        scale_decimal(threshold, min_exp),
    ) {
        (Some(a), Some(b)) => a < b,
        _ => false,
    }
}

/// Returns true when `(mag / total) * 100 < pct` using exact integer scaling.
fn percent_less_than(mag: i128, total: i128, pct: Decimal) -> bool {
    if total <= 0 {
        return false;
    }
    if pct.digits <= 0 {
        return false;
    }
    let pct_scale = i128::from(PERCENT);
    if pct.exponent >= 0 {
        let Some(p) = scale_decimal(pct, 0) else {
            return false;
        };
        mag.saturating_mul(pct_scale) < total.saturating_mul(p)
    } else {
        let Ok(shift) = u32::try_from(-pct.exponent) else {
            return false;
        };
        let Some(pow) = i128::from(TENTHS).checked_pow(shift) else {
            return false;
        };
        mag.saturating_mul(pct_scale).saturating_mul(pow)
            < total.saturating_mul(i128::from(pct.digits))
    }
}

/// Partitions `values` into primary and secondary 0-based indices according to `split`.
fn partition_points(
    values: &[Option<Decimal>],
    (mags, total): (&[i128], i128),
    split: &OfPieSplit,
) -> SplitIndices {
    let n = values.len();
    let mut is_secondary = vec![false; n];
    match split {
        OfPieSplit::Auto => mark_trailing(
            &mut is_secondary,
            n.div_ceil(CHART_OF_PIE_AUTO_SPLIT_DIVISOR),
        ),
        OfPieSplit::Pos(k) => mark_trailing(&mut is_secondary, (*k).min(n)),
        OfPieSplit::Val(threshold) => {
            for (flag, &v) in is_secondary.iter_mut().zip(values) {
                *flag = mag_less_than(v, *threshold);
            }
        }
        OfPieSplit::Percent(pct) => {
            for (flag, &mag) in is_secondary.iter_mut().zip(mags) {
                *flag = percent_less_than(mag, total, *pct);
            }
        }
        OfPieSplit::Cust(indices) => {
            for &idx in indices {
                if let Some(flag) = is_secondary.get_mut(idx) {
                    *flag = true;
                }
            }
        }
    }
    let mut primary = Vec::with_capacity(n);
    let mut secondary = Vec::with_capacity(n);
    for (idx, sec) in is_secondary.into_iter().enumerate() {
        if sec {
            secondary.push(idx);
        } else {
            primary.push(idx);
        }
    }
    SplitIndices { primary, secondary }
}

fn mark_trailing(flags: &mut [bool], take: usize) {
    let skip = flags.len().saturating_sub(take);
    for flag in flags.iter_mut().skip(skip) {
        *flag = true;
    }
}

fn rounded_len(num: i128, den: i128) -> Option<Length> {
    Some(Length::from_units(
        i64::try_from(fixed::rounded(num, den)).ok()?,
    ))
}

/// Computes `(start, swing)` in 60,000ths of a degree clockwise from 3 o'clock (`0`).
fn angles_from_weights(weights: &[i128], start_units: i64) -> Option<Vec<(i64, i64)>> {
    let total: i128 = weights.iter().copied().sum();
    if total <= 0 {
        return Some(vec![(start_units, 0); weights.len()]);
    }
    let full = i128::from(FULL_TURN);
    let mut sum = 0_i128;
    let mut cur = start_units;
    let mut out = Vec::with_capacity(weights.len());
    for &w in weights {
        sum = sum.checked_add(w)?;
        let end = start_units + i64::try_from(fixed::rounded(sum * full, total)).ok()?;
        out.push((cur, end - cur));
        cur = end;
    }
    Some(out)
}

/// Exact integer tangent points on circle `(c2, r2)` from primary "Other" wedge corners.
fn pie_connector_tangents(
    p_top: Point,
    p_bot: Point,
    (c2, r2): (Point, Length),
) -> Option<(Point, Point)> {
    Some((
        circle_tangent(p_top, c2, r2, true)?,
        circle_tangent(p_bot, c2, r2, false)?,
    ))
}

fn circle_tangent(p: Point, c2: Point, r2: Length, upper: bool) -> Option<Point> {
    let vx = i128::from((p.x - c2.x).units());
    let vy = i128::from((p.y - c2.y).units());
    let r = i128::from(r2.units());
    let d2 = vx.checked_mul(vx)?.checked_add(vy.checked_mul(vy)?)?;
    let r2_sq = r.checked_mul(r)?;
    if d2 <= r2_sq {
        return None;
    }
    let h = fixed::root((d2 - r2_sq).unsigned_abs());
    let bx = fixed::rounded(r2_sq * vx, d2);
    let by = fixed::rounded(r2_sq * vy, d2);
    let px = fixed::rounded(r * h * (-vy), d2);
    let py = fixed::rounded(r * h * vx, d2);
    let t1 = Point {
        x: c2.x + Length::from_units(i64::try_from(bx + px).ok()?),
        y: c2.y + Length::from_units(i64::try_from(by + py).ok()?),
    };
    let t2 = Point {
        x: c2.x + Length::from_units(i64::try_from(bx - px).ok()?),
        y: c2.y + Length::from_units(i64::try_from(by - py).ok()?),
    };
    let pick_first = if upper { t1.y < t2.y } else { t1.y > t2.y };
    Some(if pick_first { t1 } else { t2 })
}

fn of_pie_radii(
    of_pie: &OfPieGroup,
    plot: Edges<Length>,
    frame: Edges<Length>,
    auto_with_labels: bool,
) -> Option<(Length, i128)> {
    let (effective_w, max_r_by_h) = if auto_with_labels {
        let (num, den) = CHART_PIE_OUTSIDE_LABEL_SHARE;
        let shrunk_w = Length::from_units(
            i64::try_from(fixed::rounded(
                i128::from(frame.width().units()) * i128::from(num),
                i128::from(den),
            ))
            .ok()?,
        ) - CHART_PLOT_RIGHT * 2;
        let largest_h = plot.height().div_toward_zero(2);
        let shrunk_r_h = inside_labels_radius(largest_h).unwrap_or(largest_h);
        (
            shrunk_w.max(Length::from_units(1)).min(plot.width()),
            shrunk_r_h,
        )
    } else {
        (plot.width(), plot.height().div_toward_zero(2))
    };
    let two_pct = i128::from(PERCENT) * 2;
    let wf200 = match of_pie.of_type {
        OfPieType::Pie => {
            2 * (two_pct + i128::from(of_pie.gap_width) + 2 * i128::from(of_pie.second_pie_size))
        }
        OfPieType::Bar => {
            2 * two_pct + i128::from(of_pie.gap_width) + 2 * i128::from(of_pie.second_pie_size)
        }
    };
    let r1_by_w = rounded_len(i128::from(effective_w.units()) * two_pct, wf200)?;
    let r1 = max_r_by_h.min(r1_by_w);
    (r1 > Length::ZERO).then_some((r1, wf200))
}

fn secondary_geometry(of_pie: &OfPieGroup, c1: Point, r1: Length) -> Option<SecondaryGeom> {
    let r1_u = i128::from(r1.units());
    let gap = i128::from(of_pie.gap_width);
    let sec = i128::from(of_pie.second_pie_size);
    let pct = i128::from(PERCENT);
    match of_pie.of_type {
        OfPieType::Pie => {
            let r2 = rounded_len(r1_u * sec, pct)?;
            let gap_len = rounded_len(r1_u * gap, pct)?;
            Some(SecondaryGeom::Pie {
                center: Point {
                    x: c1.x + r1 + gap_len + r2,
                    y: c1.y,
                },
                radius: r2,
            })
        }
        OfPieType::Bar => {
            let bar_w = rounded_len(r1_u * sec, pct)?;
            let bar_h = bar_w * 2;
            let gap_len = rounded_len(r1_u * gap, pct * 2)?;
            let left = c1.x + r1 + gap_len;
            let top = c1.y - bar_w;
            Some(SecondaryGeom::Bar(Edges {
                left,
                top,
                right: left + bar_w,
                bottom: top + bar_h,
            }))
        }
    }
}

fn of_pie_centers(
    of_pie: &OfPieGroup,
    plot: Edges<Length>,
    frame: Edges<Length>,
    auto_labels: bool,
    (has_other, other_sum, total): (bool, i128, i128),
) -> Option<(Point, Length, i64, SecondaryGeom)> {
    let (r1, wf200) = of_pie_radii(of_pie, plot, frame, auto_labels)?;
    let total_w = rounded_len(i128::from(r1.units()) * wf200, i128::from(PERCENT) * 2)?;
    let mid_x = plot.left + plot.width().div_toward_zero(2);
    let cy = plot.top + plot.height().div_toward_zero(2);
    let c1 = Point {
        x: mid_x - total_w.div_toward_zero(2) + r1,
        y: cy,
    };
    let half_other = if has_other {
        i64::try_from(fixed::rounded(other_sum * i128::from(FULL_TURN), 2 * total)).ok()?
    } else {
        0
    };
    let sec_geom = secondary_geometry(of_pie, c1, r1)?;
    Some((c1, r1, half_other, sec_geom))
}

impl Layout<'_> {
    /// Lays out a pie-of-pie or bar-of-pie chart (`ChartGroup::OfPie`).
    pub(super) fn of_pie(
        &mut self,
        chart: &Columns,
        of_pie: &OfPieGroup,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let (plot, legend_plot) = self.pie_plot(chart, frame)?;
        let series = chart.series.first()?;
        let (mags, total, min_exp) = scaled_mags(&series.values)?;
        if total <= 0 {
            return None;
        }
        let split = partition_points(&series.values, (&mags, total), &of_pie.split);
        let other_sum: i128 = split
            .secondary
            .iter()
            .filter_map(|&i| mags.get(i).copied())
            .sum();
        let has_other = !split.secondary.is_empty() && other_sum > 0;
        let labels_cfg = match &series.labels {
            SeriesLabels::Values(cfg) => Some(cfg.as_ref()),
            SeriesLabels::Hidden | SeriesLabels::Other => None,
        };
        let auto_labels = labels_cfg.is_some() && chart.plot_place == PlotPlace::Automatic;
        let (c1, r1, half_other, sec_geom) = of_pie_centers(
            of_pie,
            plot,
            frame,
            auto_labels,
            (has_other, other_sum, total),
        )?;
        let all_paints = self.slice_paints(&of_pie.fills)?;
        let all_strokes = self.slice_strokes(&of_pie.outlines);
        let mut items = Vec::new();
        let (pri_angles, sec_angles, sec_bar_rects) = self.paint_of_pie_bodies(
            of_pie,
            (&split, &mags, has_other, other_sum),
            (&all_paints, &all_strokes),
            (c1, r1, half_other, sec_geom),
            &mut items,
        )?;
        let data_labels = labels_cfg.is_none_or(|cfg| {
            self.of_pie_data_labels(
                chart,
                series,
                cfg,
                &split,
                (has_other, other_sum, total, min_exp),
                (c1, r1, &pri_angles),
                (sec_geom, &sec_angles, &sec_bar_rects),
                &mut items,
            )
            .is_some()
        });
        let (axes_and_legend, extra) = self.radial_chrome(chart, legend_plot, frame);
        items.extend(extra);
        let slice_outlines = !all_strokes.contains(&SliceStroke::LeftOut);
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels,
                slice_outlines,
                units: UnitParts::ALL,
            },
        ))
    }

    #[expect(
        clippy::type_complexity,
        reason = "private helper returning primary angles, secondary angles, and bar rectangles"
    )]
    fn paint_of_pie_bodies(
        &self,
        of_pie: &OfPieGroup,
        (split, mags, has_other, other_sum): (&SplitIndices, &[i128], bool, i128),
        paints_strokes: (&[SlicePaint], &[SliceStroke]),
        (c1, r1, half_other, sec_geom): (Point, Length, i64, SecondaryGeom),
        items: &mut Vec<Item>,
    ) -> Option<(Vec<(i64, i64)>, Vec<(i64, i64)>, Vec<Edges<Length>>)> {
        if has_other && let Some(look) = &of_pie.ser_lines {
            self.push_of_pie_connectors(look, (c1, r1, half_other), sec_geom, items);
        }
        let pri_angles = self.push_of_pie_primary(
            of_pie,
            (split, mags, has_other, other_sum),
            paints_strokes,
            (c1, r1, half_other),
            items,
        )?;
        let (sec_angles, sec_bar_rects) = if has_other {
            self.push_of_pie_secondary(
                (&split.secondary, mags, other_sum),
                paints_strokes,
                (sec_geom, half_other),
                items,
            )?
        } else {
            (Vec::new(), Vec::new())
        };
        Some((pri_angles, sec_angles, sec_bar_rects))
    }

    fn push_of_pie_connectors(
        &self,
        look: &ShapeLook,
        (c1, r1, half_other): (Point, Length, i64),
        sec_geom: SecondaryGeom,
        items: &mut Vec<Item>,
    ) {
        let [sin_a, cos_a] = fixed::sin_cos(i128::from(half_other) * fixed::ONE);
        let Ok(dx) = i64::try_from(fixed::product(i128::from(r1.units()), cos_a)) else {
            return;
        };
        let Ok(dy) = i64::try_from(fixed::product(i128::from(r1.units()), sin_a)) else {
            return;
        };
        let p_top = Point {
            x: c1.x + Length::from_units(dx),
            y: c1.y - Length::from_units(dy),
        };
        let p_bot = Point {
            x: c1.x + Length::from_units(dx),
            y: c1.y + Length::from_units(dy),
        };
        match sec_geom {
            SecondaryGeom::Pie { center, radius } => {
                if let Some((t_top, t_bot)) = pie_connector_tangents(p_top, p_bot, (center, radius))
                {
                    self.push_connector_line(look, p_top, t_top, items);
                    self.push_connector_line(look, p_bot, t_bot, items);
                }
            }
            SecondaryGeom::Bar(rect) => {
                self.push_connector_line(
                    look,
                    p_top,
                    Point {
                        x: rect.left,
                        y: rect.top,
                    },
                    items,
                );
                self.push_connector_line(
                    look,
                    p_bot,
                    Point {
                        x: rect.left,
                        y: rect.bottom,
                    },
                    items,
                );
            }
        }
    }

    fn push_of_pie_primary(
        &self,
        of_pie: &OfPieGroup,
        (split, mags, has_other, other_sum): (&SplitIndices, &[i128], bool, i128),
        (all_paints, all_strokes): (&[SlicePaint<'_>], &[SliceStroke]),
        (c1, r1, half_other): (Point, Length, i64),
        items: &mut Vec<Item>,
    ) -> Option<Vec<(i64, i64)>> {
        let other_paints = self.slice_paints(std::slice::from_ref(&of_pie.other_fill))?;
        let other_strokes = self.slice_strokes(std::slice::from_ref(&of_pie.other_outline));
        let mut weights: Vec<i128> = split
            .primary
            .iter()
            .filter_map(|&i| mags.get(i).copied())
            .collect();
        let mut paints: Vec<SlicePaint<'_>> = split
            .primary
            .iter()
            .filter_map(|&i| all_paints.get(i).cloned())
            .collect();
        let mut strokes: Vec<SliceStroke> = split
            .primary
            .iter()
            .filter_map(|&i| all_strokes.get(i).copied())
            .collect();
        if has_other {
            weights.push(other_sum);
            paints.push(other_paints.first()?.clone());
            strokes.push(*other_strokes.first()?);
        }
        let angles = angles_from_weights(&weights, half_other)?;
        let zero_exp = vec![0_u32; angles.len()];
        let scheme = &self.shaper.theme().shapes.colors;
        let slices = pie_slices((c1, r1), &angles, (&paints, &strokes), &zero_exp, scheme)?;
        items.extend(slices.into_iter().flat_map(|(_, drawn)| drawn));
        Some(angles)
    }

    #[expect(
        clippy::type_complexity,
        reason = "private helper returning secondary slice angles and bar rectangles"
    )]
    fn push_of_pie_secondary(
        &self,
        (secondary, mags, other_sum): (&[usize], &[i128], i128),
        (all_paints, all_strokes): (&[SlicePaint<'_>], &[SliceStroke]),
        (sec_geom, half_other): (SecondaryGeom, i64),
        items: &mut Vec<Item>,
    ) -> Option<(Vec<(i64, i64)>, Vec<Edges<Length>>)> {
        let weights: Vec<i128> = secondary
            .iter()
            .filter_map(|&i| mags.get(i).copied())
            .collect();
        let paints: Vec<SlicePaint<'_>> = secondary
            .iter()
            .filter_map(|&i| all_paints.get(i).cloned())
            .collect();
        let strokes: Vec<SliceStroke> = secondary
            .iter()
            .filter_map(|&i| all_strokes.get(i).copied())
            .collect();
        let scheme = &self.shaper.theme().shapes.colors;
        match sec_geom {
            SecondaryGeom::Pie { center, radius } => {
                let angles = angles_from_weights(&weights, half_other)?;
                let zero_exp = vec![0_u32; angles.len()];
                let slices = pie_slices(
                    (center, radius),
                    &angles,
                    (&paints, &strokes),
                    &zero_exp,
                    scheme,
                )?;
                items.extend(slices.into_iter().flat_map(|(_, drawn)| drawn));
                Some((angles, Vec::new()))
            }
            SecondaryGeom::Bar(bar) => {
                let rects = self.push_secondary_bar(
                    bar,
                    (&weights, other_sum),
                    (&paints, &strokes),
                    items,
                )?;
                Some((Vec::new(), rects))
            }
        }
    }

    fn push_secondary_bar(
        &self,
        bar: Edges<Length>,
        (weights, other_sum): (&[i128], i128),
        (paints, strokes): (&[SlicePaint<'_>], &[SliceStroke]),
        items: &mut Vec<Item>,
    ) -> Option<Vec<Edges<Length>>> {
        let scheme = &self.shaper.theme().shapes.colors;
        let looks = (&self.shaper.theme().shapes, &self.context.quirks);
        let bar_h = i128::from(bar.height().units());
        let mut rects = Vec::with_capacity(weights.len());
        let mut sum = 0_i128;
        let mut prev_y = bar.top;
        for ((&w, paint), &stroke_look) in weights.iter().zip(paints).zip(strokes) {
            sum = sum.checked_add(w)?;
            let next_y = bar.top + rounded_len(bar_h * sum, other_sum)?;
            let rect = Edges {
                left: bar.left,
                top: prev_y,
                right: bar.right,
                bottom: next_y,
            };
            prev_y = next_y;
            rects.push(rect);
            let cmds = rect_commands(rect);
            items.push(slice_rect_item(paint, cmds, rect, scheme)?);
            if let SliceStroke::Round { paint, width } = stroke_look {
                let look = ShapeLook::plain(Geometry::Rect, None, Some((paint.color, width)));
                push_box_border(&look, rect, looks, items);
            }
        }
        Some(rects)
    }

    fn push_connector_line(&self, look: &ShapeLook, p0: Point, p1: Point, items: &mut Vec<Item>) {
        let Some((rgb, opacity, width)) = look.line(&self.shaper.theme().shapes) else {
            return;
        };
        let half = width.div_toward_zero(2);
        if let Some(outline) = stroke::band(p0, p1, half) {
            let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
            items.push(paint.layered_item(path(outline.to_vec(), paint.color)));
        }
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::type_complexity,
        reason = "private helper forwarding grouped primary and secondary label geometry"
    )]
    fn of_pie_data_labels(
        &mut self,
        chart: &Columns,
        series: &Series,
        labels: &DataLabelText,
        split: &SplitIndices,
        (has_other, other_sum, total, min_exp): (bool, i128, i128, i32),
        (c1, r1, pri_angles): (Point, Length, &[(i64, i64)]),
        (sec_geom, sec_angles, sec_bar_rects): (SecondaryGeom, &[(i64, i64)], &[Edges<Length>]),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let percents = slice_percents(&series.values, None);
        let pct_of = |idx: usize| percents.as_ref().and_then(|v| v.get(idx)?.as_deref());
        for (pos, &idx) in split.primary.iter().enumerate() {
            let &(start, swing) = pri_angles.get(pos)?;
            self.push_of_pie_slice_label(
                chart,
                (series, labels),
                (idx, pct_of(idx)),
                (c1, r1, start, swing),
                items,
            )?;
        }
        if has_other {
            let &(start, swing) = pri_angles.get(split.primary.len())?;
            self.push_of_pie_other_label(
                series,
                labels,
                (other_sum, total, min_exp),
                (c1, r1, start, swing),
                items,
            )?;
        }
        for (pos, &idx) in split.secondary.iter().enumerate() {
            self.push_of_pie_secondary_label(
                chart,
                (series, labels),
                (pos, idx, pct_of(idx)),
                (sec_geom, sec_angles, sec_bar_rects),
                items,
            )?;
        }
        Some(())
    }

    fn push_of_pie_slice_label(
        &mut self,
        chart: &Columns,
        (series, labels): (&Series, &DataLabelText),
        (idx, percent): (usize, Option<&str>),
        (center, radius, start, swing): (Point, Length, i64, i64),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        if swing == 0 {
            return Some(());
        }
        let Some(val) = series.values.get(idx).copied().flatten() else {
            return Some(());
        };
        let Some((eff_labels, _, _)) = resolve_point_label(labels, idx) else {
            return Some(());
        };
        let cat = category_name_at(chart, idx);
        let Some((text, own_color)) = format_label_parts(
            eff_labels,
            &LabelPoint {
                series_name: series.name.as_deref(),
                category_name: cat,
                category_index: idx,
                value: val,
                bubble_size: None,
                percent: percent.map(str::to_owned),
                rich_lines: None,
            },
        ) else {
            return Some(());
        };
        let pt = self.place_slice_label_center(
            center,
            radius,
            (start + swing / 2, swing),
            &text,
            eff_labels,
        )?;
        self.paint_centered_label(eff_labels, &text, own_color, pt, items)
    }

    fn push_of_pie_other_label(
        &mut self,
        series: &Series,
        labels: &DataLabelText,
        (other_sum, total, min_exp): (i128, i128, i32),
        (c1, r1, start, swing): (Point, Length, i64, i64),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        if swing == 0 {
            return Some(());
        }
        let other_val = Decimal {
            digits: i64::try_from(other_sum).ok()?,
            exponent: min_exp,
        }
        .normalized();
        let other_pct = format!(
            "{}%",
            fixed::rounded(other_sum * i128::from(PERCENT), total)
        );
        let Some((text, own_color)) = format_label_parts(
            labels,
            &LabelPoint {
                series_name: series.name.as_deref(),
                category_name: Some("Other"),
                category_index: series.values.len(),
                value: other_val,
                bubble_size: None,
                percent: Some(other_pct),
                rich_lines: None,
            },
        ) else {
            return Some(());
        };
        let pt =
            self.place_slice_label_center(c1, r1, (start + swing / 2, swing), &text, labels)?;
        self.paint_centered_label(labels, &text, own_color, pt, items)
    }

    #[expect(
        clippy::type_complexity,
        reason = "private helper grouping secondary geometry with angle and bar slices"
    )]
    fn push_of_pie_secondary_label(
        &mut self,
        chart: &Columns,
        (series, labels): (&Series, &DataLabelText),
        (pos, idx, percent): (usize, usize, Option<&str>),
        (sec_geom, sec_angles, sec_bar_rects): (SecondaryGeom, &[(i64, i64)], &[Edges<Length>]),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        match sec_geom {
            SecondaryGeom::Pie { center, radius } => {
                let &(start, swing) = sec_angles.get(pos)?;
                self.push_of_pie_slice_label(
                    chart,
                    (series, labels),
                    (idx, percent),
                    (center, radius, start, swing),
                    items,
                )
            }
            SecondaryGeom::Bar(_) => {
                let &rect = sec_bar_rects.get(pos)?;
                let Some(val) = series.values.get(idx).copied().flatten() else {
                    return Some(());
                };
                let Some((eff_labels, _, _)) = resolve_point_label(labels, idx) else {
                    return Some(());
                };
                let cat = category_name_at(chart, idx);
                let Some((text, own_color)) = format_label_parts(
                    eff_labels,
                    &LabelPoint {
                        series_name: series.name.as_deref(),
                        category_name: cat,
                        category_index: idx,
                        value: val,
                        bubble_size: None,
                        percent: percent.map(str::to_owned),
                        rich_lines: None,
                    },
                ) else {
                    return Some(());
                };
                let props = super::labels::data_label_props(eff_labels);
                let width = self.text_width(&props, &text);
                let (in_x, _) = CHART_DATA_LABEL_INSETS;
                let center = Point {
                    x: rect.right + in_x * 2 + width.div_toward_zero(2),
                    y: rect.top + rect.height().div_toward_zero(2),
                };
                self.paint_centered_label(eff_labels, &text, own_color, center, items)
            }
        }
    }

    fn place_slice_label_center(
        &mut self,
        center: Point,
        radius: Length,
        (bisector, swing): (i64, i64),
        text: &str,
        labels: &DataLabelText,
    ) -> Option<Point> {
        let props = super::labels::data_label_props(labels);
        let lines = self.lines_of(&props)?;
        let width = self.text_width(&props, text);
        let fit_text = super::best_fit::FitText {
            size: (width, lines.line),
            lines: Vec::new(),
        };
        if let Some(pt) = best_fit((center, radius), (bisector, swing), &fit_text) {
            return Some(pt);
        }
        let [sin_b, cos_b] = fixed::sin_cos(i128::from(bisector) * fixed::ONE);
        let (num, den) = CHART_OF_PIE_INSIDE_LABEL_RADIUS;
        let dist = i128::from(radius.units()) * i128::from(num) / i128::from(den);
        let dx = Length::from_units(i64::try_from(fixed::product(dist, cos_b)).ok()?);
        let dy = Length::from_units(i64::try_from(fixed::product(dist, sin_b)).ok()?);
        let _ = DEGREE;
        Some(Point {
            x: center.x + dx,
            y: center.y + dy,
        })
    }

    fn paint_centered_label(
        &mut self,
        labels: &DataLabelText,
        text: &str,
        own_color: Option<f_office_paint::Rgb>,
        center: Point,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let props = super::labels::data_label_props(labels);
        let lines = self.lines_of(&props)?;
        let shaped = self.chart_text(&props, text)?;
        let width = shaped.width();
        let left = center.x - width.div_toward_zero(2);
        let baseline = center.y + lines.top - lines.line.div_toward_zero(2);
        let color = own_color.unwrap_or_else(|| {
            labels
                .fill
                .as_ref()
                .and_then(|c| c.resolve(&self.shaper.theme().shapes.colors))
                .map_or(f_office_paint::Rgb::BLACK, |(rgb, _)| rgb)
        });
        if let Some(box_look) = &labels.box_look {
            let (in_x, in_y) = CHART_DATA_LABEL_INSETS;
            let rect = Edges {
                left: left - in_x,
                top: center.y - lines.line.div_toward_zero(2) - in_y,
                right: left + width + in_x,
                bottom: center.y + lines.line.div_toward_zero(2) + in_y,
            };
            let looks = (&self.shaper.theme().shapes, &self.context.quirks);
            push_box_fill(&box_look.look, rect, looks, items);
            push_box_border(&box_look.look, rect, looks, items);
        }
        shaped.push_items(left, baseline, color, items)?;
        Some(())
    }
}

fn rect_commands(rect: Edges<Length>) -> Vec<PathCommand> {
    vec![
        PathCommand::MoveTo(Point {
            x: rect.left,
            y: rect.top,
        }),
        PathCommand::LineTo(Point {
            x: rect.right,
            y: rect.top,
        }),
        PathCommand::LineTo(Point {
            x: rect.right,
            y: rect.bottom,
        }),
        PathCommand::LineTo(Point {
            x: rect.left,
            y: rect.bottom,
        }),
        PathCommand::Close,
    ]
}

fn slice_rect_item(
    paint: &SlicePaint<'_>,
    cmds: Vec<PathCommand>,
    rect: Edges<Length>,
    scheme: &SchemeColors,
) -> Option<Item> {
    match paint {
        SlicePaint::Solid(p) => Some(p.layered_item(path(cmds, p.color))),
        SlicePaint::Gradient(g) => {
            let bounds = (
                Point {
                    x: rect.left,
                    y: rect.top,
                },
                Point {
                    x: rect.right,
                    y: rect.bottom,
                },
            );
            Some(Item::Gradient(g.fill_path(
                cmds,
                FillRule::NonZero,
                bounds,
                scheme,
            )?))
        }
    }
}

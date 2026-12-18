//! Pie-of-pie and bar-of-pie layout (`ChartGroup::OfPie`, ECMA-376 Part 1, 21.2.2.126).
//!
//! Splits the single series into primary slices plus an aggregated "Other" slice centered at
//! 3 o'clock (`0°`), places the split-off points in a secondary pie (`OfPieType::Pie`) or stacked
//! vertical bar (`OfPieType::Bar`) to the right, and optionally draws two `<c:serLines>`
//! connectors behind both shapes.

use std::f64::consts::PI;

use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_paint::{FillRule, Item, PathCommand, Point, stroke};
use f_office_units::scale::{DEGREE, FULL_TURN};
use f_office_units::{Edges, Length};

use super::best_fit::best_fit;
use super::labels::{LabelPoint, category_name_at, format_label_parts, resolve_point_label};
use super::pie::{SlicePaint, pie_slices, slice_percents};
use super::{DrawnParts, UnitParts, path, push_box_border, push_box_fill};
use crate::chart::{
    Columns, DataLabelText, Decimal, OfPieGroup, OfPieSplit, OfPieType, PlotPlace, Series,
    SeriesLabels,
};
use crate::layout::Layout;
use crate::layout::decisions::{self, SliceStroke};
use crate::params::{CHART_DATA_LABEL_INSETS, CHART_PIE_OUTSIDE_LABEL_SHARE, CHART_PLOT_RIGHT};

/// Point indices partitioned between the primary pie and the secondary pie or bar.
struct SplitIndices {
    primary: Vec<usize>,
    secondary: Vec<usize>,
}

/// Partition `values` into primary and secondary 0-based indices according to `split`.
fn partition_points(values: &[Option<Decimal>], split: &OfPieSplit) -> SplitIndices {
    let n = values.len();
    let mags: Vec<f64> = values
        .iter()
        .map(|v| v.map_or(0.0, |d| decimal_to_f64(d).abs()))
        .collect();
    let total: f64 = mags.iter().sum();

    let mut is_secondary = vec![false; n];
    match split {
        OfPieSplit::Auto => {
            let take = n.div_ceil(3);
            for flag in is_secondary.iter_mut().skip(n.saturating_sub(take)) {
                *flag = true;
            }
        }
        OfPieSplit::Pos(k) => {
            let take = (*k).min(n);
            for flag in is_secondary.iter_mut().skip(n.saturating_sub(take)) {
                *flag = true;
            }
        }
        OfPieSplit::Val(threshold) => {
            let t = decimal_to_f64(*threshold);
            for (flag, &mag) in is_secondary.iter_mut().zip(&mags) {
                if mag < t {
                    *flag = true;
                }
            }
        }
        OfPieSplit::Percent(pct) => {
            let t = decimal_to_f64(*pct);
            if total > 0.0 {
                for (flag, &mag) in is_secondary.iter_mut().zip(&mags) {
                    if (mag / total) * 100.0 < t {
                        *flag = true;
                    }
                }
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

fn decimal_to_f64(d: Decimal) -> f64 {
    (d.digits as f64) * 10_f64.powi(d.exponent)
}

fn f64_to_decimal(v: f64) -> Decimal {
    let rounded = (v * 100.0).round();
    if (rounded - v.round() * 100.0).abs() < 0.005 {
        #[allow(clippy::cast_possible_truncation)]
        return Decimal {
            digits: v.round() as i64,
            exponent: 0,
        };
    }
    #[allow(clippy::cast_possible_truncation)]
    Decimal {
        digits: rounded as i64,
        exponent: -2,
    }
}

fn pt_len(v: f64) -> Length {
    #[allow(clippy::cast_possible_truncation)]
    let units = (v * (Length::UNITS_PER_POINT as f64)).round() as i64;
    Length::from_units(units)
}

fn len_pt(v: Length) -> f64 {
    (v.units() as f64) / (Length::UNITS_PER_POINT as f64)
}

/// Computes `(start, swing)` in 60,000ths of a degree clockwise from 3 o'clock (`0`) for slice
/// weights `weights` starting at `start_units`.
fn angles_from_weights(weights: &[f64], start_units: i64) -> Vec<(i64, i64)> {
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return vec![(start_units, 0); weights.len()];
    }
    let full = FULL_TURN as f64;
    let mut sum = 0.0;
    let mut cur = start_units;
    let mut out = Vec::with_capacity(weights.len());
    for &w in weights {
        sum += w;
        #[allow(clippy::cast_possible_truncation)]
        let end = start_units + ((sum / total) * full).round() as i64;
        out.push((cur, end - cur));
        cur = end;
    }
    out
}

/// Computes upper and lower tangent points on circle `(cx2, cy, r2)` from primary "Other" wedge
/// corners `p_top` and `p_bot`.
fn pie_connector_tangents(
    p_top: (f64, f64),
    p_bot: (f64, f64),
    (cx2, cy, r2): (f64, f64, f64),
) -> Option<((f64, f64), (f64, f64))> {
    let tangent = |(px, py): (f64, f64), upper: bool| -> Option<(f64, f64)> {
        let dx = cx2 - px;
        let dy = cy - py;
        let d = dx.hypot(dy);
        if d <= r2 || d == 0.0 {
            return None;
        }
        let ang_cp = (-dy).atan2(-dx);
        let gamma = (r2 / d).clamp(-1.0, 1.0).acos();
        let t1 = (
            cx2 + r2 * (ang_cp + gamma).cos(),
            cy + r2 * (ang_cp + gamma).sin(),
        );
        let t2 = (
            cx2 + r2 * (ang_cp - gamma).cos(),
            cy + r2 * (ang_cp - gamma).sin(),
        );
        if upper {
            Some(if t1.1 < t2.1 { t1 } else { t2 })
        } else {
            Some(if t1.1 > t2.1 { t1 } else { t2 })
        }
    };
    Some((tangent(p_top, true)?, tangent(p_bot, false)?))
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
        let split = partition_points(&series.values, &of_pie.split);
        let mags: Vec<f64> = series
            .values
            .iter()
            .map(|v| v.map_or(0.0, |d| decimal_to_f64(d).abs()))
            .collect();
        let total: f64 = mags.iter().sum();
        if total <= 0.0 {
            return None;
        }
        let other_sum: f64 = split
            .secondary
            .iter()
            .map(|&i| mags.get(i).copied().unwrap_or(0.0))
            .sum();
        let has_other = !split.secondary.is_empty() && other_sum > 0.0;

        let all_paints = self.slice_paints(&of_pie.fills)?;
        let all_strokes = self.slice_strokes(&of_pie.outlines);
        let other_paints = self.slice_paints(std::slice::from_ref(&of_pie.other_fill))?;
        let other_strokes = self.slice_strokes(std::slice::from_ref(&of_pie.other_outline));
        let other_paint = *other_paints.first()?;
        let other_stroke = *other_strokes.first()?;

        let labels_cfg = match &series.labels {
            SeriesLabels::Values(cfg) => Some(cfg.as_ref()),
            SeriesLabels::Hidden | SeriesLabels::Other => None,
        };
        let (effective_w, max_r_by_h) =
            if labels_cfg.is_some() && chart.plot_place == PlotPlace::Automatic {
                let (num, den) = CHART_PIE_OUTSIDE_LABEL_SHARE;
                let shrunk_w = (len_pt(frame.width()) * (num as f64) / (den as f64))
                    - 2.0 * len_pt(CHART_PLOT_RIGHT);
                let largest_h = plot.height().div_toward_zero(2);
                let shrunk_r_h =
                    super::pie::inside_labels_radius(largest_h).map_or(len_pt(largest_h), len_pt);
                (shrunk_w.max(1.0).min(len_pt(plot.width())), shrunk_r_h)
            } else {
                (len_pt(plot.width()), len_pt(plot.height()) / 2.0)
            };
        let mid_x = (len_pt(plot.left) + len_pt(plot.right)) / 2.0;
        let cy = (len_pt(plot.top) + len_pt(plot.bottom)) / 2.0;

        let gap_ratio = (of_pie.gap_width as f64) / 100.0;
        let sec_ratio = (of_pie.second_pie_size as f64) / 100.0;
        let width_factor = match of_pie.of_type {
            OfPieType::Pie => 2.0 + gap_ratio + 2.0 * sec_ratio,
            OfPieType::Bar => 2.0 + 0.5 * gap_ratio + sec_ratio,
        };
        let r1 = max_r_by_h.min(effective_w / width_factor);
        if r1 <= 0.0 {
            return None;
        }
        let total_w = r1 * width_factor;
        let left_edge = mid_x - total_w / 2.0;
        let cx1 = left_edge + r1;

        let other_frac = if has_other { other_sum / total } else { 0.0 };
        let alpha_rad = PI * other_frac;
        #[allow(clippy::cast_possible_truncation)]
        let half_other_units = (other_frac * (FULL_TURN as f64) / 2.0).round() as i64;
        let primary_start = half_other_units;

        let mut pri_weights: Vec<f64> = split
            .primary
            .iter()
            .map(|&i| mags.get(i).copied().unwrap_or(0.0))
            .collect();
        let mut pri_paints: Vec<SlicePaint<'_>> = split
            .primary
            .iter()
            .filter_map(|&i| all_paints.get(i).copied())
            .collect();
        let mut pri_strokes: Vec<SliceStroke> = split
            .primary
            .iter()
            .filter_map(|&i| all_strokes.get(i).copied())
            .collect();
        if has_other {
            pri_weights.push(other_sum);
            pri_paints.push(other_paint);
            pri_strokes.push(other_stroke);
        }
        let pri_angles = angles_from_weights(&pri_weights, primary_start);

        let mut items = Vec::new();
        let scheme = &self.shaper.theme().shapes.colors;
        let c1 = Point {
            x: pt_len(cx1),
            y: pt_len(cy),
        };
        let r1_len = pt_len(r1);

        // 1. Connector lines (`<c:serLines>`) drawn BEHIND both shapes.
        let p_top = (cx1 + r1 * alpha_rad.cos(), cy - r1 * alpha_rad.sin());
        let p_bot = (cx1 + r1 * alpha_rad.cos(), cy + r1 * alpha_rad.sin());
        let (sec_pie_geom, sec_bar_geom) = match of_pie.of_type {
            OfPieType::Pie => {
                let r2 = r1 * sec_ratio;
                let cx2 = cx1 + r1 + r1 * gap_ratio + r2;
                (Some((cx2, cy, r2)), None)
            }
            OfPieType::Bar => {
                let bar_w = r1 * sec_ratio;
                let bar_h = 2.0 * bar_w;
                let bar_left = cx1 + r1 + 0.5 * r1 * gap_ratio;
                let bar_top = cy - bar_h / 2.0;
                (None, Some((bar_left, bar_top, bar_w, bar_h)))
            }
        };

        if has_other {
            if let Some(look) = &of_pie.ser_lines {
                if let Some((cx2, cy2, r2)) = sec_pie_geom {
                    if let Some((t_top, t_bot)) =
                        pie_connector_tangents(p_top, p_bot, (cx2, cy2, r2))
                    {
                        self.push_connector_line(look, p_top, t_top, &mut items);
                        self.push_connector_line(look, p_bot, t_bot, &mut items);
                    }
                } else if let Some((bar_left, bar_top, _, bar_h)) = sec_bar_geom {
                    self.push_connector_line(look, p_top, (bar_left, bar_top), &mut items);
                    self.push_connector_line(look, p_bot, (bar_left, bar_top + bar_h), &mut items);
                }
            }
        }

        // 2. Primary pie slices (primary items + "Other").
        let zero_exp = vec![0_u32; pri_angles.len()];
        let pri_slices = pie_slices(
            (c1, r1_len),
            &pri_angles,
            (&pri_paints, &pri_strokes),
            &zero_exp,
            scheme,
        )?;
        items.extend(pri_slices.into_iter().flat_map(|(_, drawn)| drawn));

        // 3. Secondary pie or stacked bar.
        let mut sec_angles = Vec::new();
        let mut sec_bar_rects = Vec::new();
        if has_other {
            let sec_weights: Vec<f64> = split
                .secondary
                .iter()
                .map(|&i| mags.get(i).copied().unwrap_or(0.0))
                .collect();
            let sec_paints: Vec<SlicePaint<'_>> = split
                .secondary
                .iter()
                .filter_map(|&i| all_paints.get(i).copied())
                .collect();
            let sec_strokes: Vec<SliceStroke> = split
                .secondary
                .iter()
                .filter_map(|&i| all_strokes.get(i).copied())
                .collect();
            if let Some((cx2, cy2, r2)) = sec_pie_geom {
                sec_angles = angles_from_weights(&sec_weights, primary_start);
                let sec_exp = vec![0_u32; sec_angles.len()];
                let sec_slices = pie_slices(
                    (
                        Point {
                            x: pt_len(cx2),
                            y: pt_len(cy2),
                        },
                        pt_len(r2),
                    ),
                    &sec_angles,
                    (&sec_paints, &sec_strokes),
                    &sec_exp,
                    scheme,
                )?;
                items.extend(sec_slices.into_iter().flat_map(|(_, drawn)| drawn));
            } else if let Some((bar_left, bar_top, bar_w, bar_h)) = sec_bar_geom {
                let mut cur_y = bar_top;
                for ((&w, &paint), &stroke_look) in
                    sec_weights.iter().zip(&sec_paints).zip(&sec_strokes)
                {
                    let seg_h = bar_h * (w / other_sum);
                    let rect = Edges {
                        left: pt_len(bar_left),
                        top: pt_len(cur_y),
                        right: pt_len(bar_left + bar_w),
                        bottom: pt_len(cur_y + seg_h),
                    };
                    sec_bar_rects.push(rect);
                    let cmds = vec![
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
                    ];
                    let fill_item = match paint {
                        SlicePaint::Solid(p) => p.layered_item(path(cmds, p.color)),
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
                            Item::Gradient(g.fill_path(cmds, FillRule::NonZero, bounds, scheme)?)
                        }
                    };
                    items.push(fill_item);
                    if let SliceStroke::Round { paint, width } = stroke_look {
                        let look =
                            ShapeLook::plain(Geometry::Rect, None, Some((paint.color, width)));
                        let looks = (&self.shaper.theme().shapes, &self.context.quirks);
                        push_box_border(&look, rect, looks, &mut items);
                    }
                    cur_y += seg_h;
                }
            }
        }

        // 4. Data labels on primary slices (including "Other") and secondary slices/segments.
        let mut data_labels = true;
        if let Some(cfg) = labels_cfg {
            let drawn = self.of_pie_data_labels(
                chart,
                series,
                cfg,
                &split,
                (has_other, other_sum, total),
                (c1, r1_len, &pri_angles),
                (sec_pie_geom, &sec_angles, &sec_bar_rects),
            );
            if let Some(lbl_items) = drawn {
                items.extend(lbl_items);
            } else {
                data_labels = false;
            }
        }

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

    fn push_connector_line(
        &self,
        look: &ShapeLook,
        from: (f64, f64),
        to: (f64, f64),
        items: &mut Vec<Item>,
    ) {
        let Some((rgb, opacity, width)) = look.line(&self.shaper.theme().shapes) else {
            return;
        };
        let p0 = Point {
            x: pt_len(from.0),
            y: pt_len(from.1),
        };
        let p1 = Point {
            x: pt_len(to.0),
            y: pt_len(to.1),
        };
        let half = width.div_toward_zero(2);
        if let Some(outline) = stroke::band(p0, p1, half) {
            let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
            items.push(paint.layered_item(path(outline.to_vec(), paint.color)));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn of_pie_data_labels(
        &mut self,
        chart: &Columns,
        series: &Series,
        labels: &DataLabelText,
        split: &SplitIndices,
        (has_other, other_sum, total): (bool, f64, f64),
        (c1, r1, pri_angles): (Point, Length, &[(i64, i64)]),
        (sec_pie_geom, sec_angles, sec_bar_rects): (
            Option<(f64, f64, f64)>,
            &[(i64, i64)],
            &[Edges<Length>],
        ),
    ) -> Option<Vec<Item>> {
        let percent_fmt = match &labels.parts.percent {
            crate::chart::PercentMode::Format(fmt) => Some(fmt),
            _ => None,
        };
        let percents = slice_percents(&series.values, percent_fmt)?;
        let mut items = Vec::new();

        // Primary slices
        for (pos, &pt_idx) in split.primary.iter().enumerate() {
            let &(start, swing) = pri_angles.get(pos)?;
            if swing == 0 {
                continue;
            }
            let Some(val) = series.values.get(pt_idx).copied().flatten() else {
                continue;
            };
            let Some((eff_labels, _, _)) = resolve_point_label(labels, pt_idx) else {
                continue;
            };
            let cat = category_name_at(chart, pt_idx);
            let pct = percents.get(pt_idx).cloned().flatten();
            let Some((text, own_color)) = format_label_parts(
                eff_labels,
                &LabelPoint {
                    series_name: series.name.as_deref(),
                    category_name: cat.as_deref(),
                    category_index: pt_idx,
                    value: val,
                    bubble_size: None,
                    percent: pct,
                    rich_lines: None,
                },
            ) else {
                continue;
            };
            let bisector = start + swing / 2;
            let center =
                self.place_slice_label_center(c1, r1, (bisector, swing), &text, eff_labels)?;
            self.paint_centered_label(eff_labels, &text, own_color, center, &mut items)?;
        }

        // Aggregated "Other" slice on primary pie
        if has_other {
            if let Some(&(start, swing)) = pri_angles.last() {
                if swing != 0 {
                    let other_dec = f64_to_decimal(other_sum);
                    #[allow(clippy::cast_possible_truncation)]
                    let other_pct = format!("{}%", ((other_sum / total) * 100.0).round() as i64);
                    if let Some((text, own_color)) = format_label_parts(
                        labels,
                        &LabelPoint {
                            series_name: series.name.as_deref(),
                            category_name: Some("Other"),
                            category_index: series.values.len(),
                            value: other_dec,
                            bubble_size: None,
                            percent: Some(other_pct),
                            rich_lines: None,
                        },
                    ) {
                        let bisector = start + swing / 2;
                        let center = self.place_slice_label_center(
                            c1,
                            r1,
                            (bisector, swing),
                            &text,
                            labels,
                        )?;
                        self.paint_centered_label(labels, &text, own_color, center, &mut items)?;
                    }
                }
            }
        }

        // Secondary pie or stacked bar
        for (pos, &pt_idx) in split.secondary.iter().enumerate() {
            let Some(val) = series.values.get(pt_idx).copied().flatten() else {
                continue;
            };
            let Some((eff_labels, _, _)) = resolve_point_label(labels, pt_idx) else {
                continue;
            };
            let cat = category_name_at(chart, pt_idx);
            let pct = percents.get(pt_idx).cloned().flatten();
            let Some((text, own_color)) = format_label_parts(
                eff_labels,
                &LabelPoint {
                    series_name: series.name.as_deref(),
                    category_name: cat.as_deref(),
                    category_index: pt_idx,
                    value: val,
                    bubble_size: None,
                    percent: pct,
                    rich_lines: None,
                },
            ) else {
                continue;
            };
            if let Some((cx2, cy2, r2)) = sec_pie_geom {
                let &(start, swing) = sec_angles.get(pos)?;
                if swing == 0 {
                    continue;
                }
                let c2 = Point {
                    x: pt_len(cx2),
                    y: pt_len(cy2),
                };
                let center = self.place_slice_label_center(
                    c2,
                    pt_len(r2),
                    (start + swing / 2, swing),
                    &text,
                    eff_labels,
                )?;
                self.paint_centered_label(eff_labels, &text, own_color, center, &mut items)?;
            } else if let Some(&rect) = sec_bar_rects.get(pos) {
                let props = super::labels::data_label_props(eff_labels);
                let width = self.text_width(&props, &text);
                let (in_x, _) = CHART_DATA_LABEL_INSETS;
                let center = Point {
                    x: rect.right + in_x * 2 + width.div_toward_zero(2),
                    y: rect.top + rect.height().div_toward_zero(2),
                };
                self.paint_centered_label(eff_labels, &text, own_color, center, &mut items)?;
            } else {
                continue;
            }
        }

        Some(items)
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
        let rad = ((bisector as f64) / (DEGREE as f64)).to_radians();
        let dist = len_pt(radius) * 0.6;
        Some(Point {
            x: pt_len(len_pt(center.x) + dist * rad.cos()),
            y: pt_len(len_pt(center.y) + dist * rad.sin()),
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

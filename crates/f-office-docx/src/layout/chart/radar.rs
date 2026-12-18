//! 2-D radar chart layout (`ChartGroup::Radar`, ECMA-376 Part 1, 21.2.2.153): `standard`,
//! `marker`, and `filled` polar charts around N evenly spaced spokes clockwise from 12 o'clock.

use std::f64::consts::PI;

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::ShapeLook;
use f_office_paint::{Item, PathCommand, Point, Rgb, stroke};
use f_office_units::{Edges, Length};

use super::labels::{
    LabelPoint, category_name_at, format_label_parts, resolve_point_label, written_plain_text,
};
use super::{DrawnParts, UnitParts, ValueAxis, path};
use crate::chart::{
    Columns, Decimal, PlotPlace, RadarGroup, RadarStyle, SeriesFill, SeriesLabels,
};
use crate::layout::Layout;
use crate::layout::decisions::{self, SolidPaint};
use crate::params::CHART_STYLE_LINE_STYLES;

fn pt_len(v: f64) -> Length {
    #[allow(clippy::cast_possible_truncation)]
    let units = (v * (Length::UNITS_PER_POINT as f64)).round() as i64;
    Length::from_units(units)
}

fn len_pt(v: Length) -> f64 {
    (v.units() as f64) / (Length::UNITS_PER_POINT as f64)
}

fn decimal_to_f64(d: Decimal) -> f64 {
    (d.digits as f64) * 10_f64.powi(d.exponent)
}

/// Spoke angle in radians clockwise from 12 o'clock (`0` = north, `PI/2` = east).
fn spoke_angle(index: usize, count: usize) -> f64 {
    2.0 * PI * (index as f64) / (count as f64)
}

/// Polar point at `(cx + r * sin(theta), cy - r * cos(theta))`.
fn polar_pt((cx, cy): (f64, f64), r: f64, theta: f64) -> Point {
    Point {
        x: pt_len(cx + r * theta.sin()),
        y: pt_len(cy - r * theta.cos()),
    }
}

impl Layout<'_> {
    /// Lays out a 2-D radar chart (`ChartGroup::Radar`).
    pub(super) fn radar(
        &mut self,
        chart: &Columns,
        radar: &RadarGroup,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let n = chart.categories;
        if n == 0 || chart.series.is_empty() {
            return None;
        }
        let (pie_plot_box, legend_plot) = self.pie_plot(chart, frame)?;
        let cat_lines = self.label_lines(chart)?;
        let val_props = super::chart_props(chart, chart.value_label_size);
        let val_lines = self.lines_of(&val_props)?;
        let show_cats = !chart.axis_forms.category_hidden;
        let show_vals = !chart.axis_forms.value_labels.absent();

        let plot_box = if chart.plot_place == PlotPlace::Automatic {
            let v_inset = if show_cats {
                (len_pt(cat_lines.line) * 5.0 / 4.0 - 5.25).max(0.0)
            } else {
                0.0
            };
            let h_inset = if show_cats {
                self.radar_max_side_label_width(chart, n)? + 6.0
            } else {
                0.0
            };
            let avail_top = len_pt(pie_plot_box.top) + v_inset;
            let avail_bot = len_pt(pie_plot_box.bottom) - v_inset;
            let avail_left = len_pt(pie_plot_box.left) + h_inset;
            let avail_right = len_pt(pie_plot_box.right) - h_inset;
            let avail_h = (avail_bot - avail_top).max(1.0);
            let avail_w = (avail_right - avail_left).max(1.0);
            let side = avail_h.min(avail_w);
            let cx = (len_pt(pie_plot_box.left) + len_pt(pie_plot_box.right)) / 2.0;
            let cy = (avail_top + avail_bot) / 2.0;
            let r = side / 2.0;
            Edges {
                left: pt_len(cx - r),
                top: pt_len(cy - r),
                right: pt_len(cx + r),
                bottom: pt_len(cy + r),
            }
        } else {
            let side = pie_plot_box.width().min(pie_plot_box.height());
            let cx = pie_plot_box.left + pie_plot_box.width().div_toward_zero(2);
            let cy = pie_plot_box.top + pie_plot_box.height().div_toward_zero(2);
            let r = side.div_toward_zero(2);
            Edges {
                left: cx - r,
                top: cy - r,
                right: cx + r,
                bottom: cy + r,
            }
        };

        let cx = (len_pt(plot_box.left) + len_pt(plot_box.right)) / 2.0;
        let cy = (len_pt(plot_box.top) + len_pt(plot_box.bottom)) / 2.0;
        let radius = len_pt(plot_box.width()).min(len_pt(plot_box.height())) / 2.0;
        if radius <= 0.0 {
            return None;
        }

        // Radial value axis fits along one spoke of length `radius`; cap automatic steps so
        // adjacent value labels do not collide (`floor(radius / val_lines.line)`).
        #[allow(clippy::cast_possible_truncation)]
        let max_steps = (radius / len_pt(val_lines.line).max(1.0)).floor().max(1.0) as i64;
        let axis = ValueAxis::for_chart(chart, max_steps)?;
        let low = decimal_to_f64(axis.low);
        let high = decimal_to_f64(axis.high);
        let span = high - low;
        if span <= 0.0 {
            return None;
        }

        let mut items = Vec::new();
        // 1. Optional plot area box fill/border.
        if let Some(plot_look) = chart.plot_area_look.as_deref() {
            let looks = (&self.shaper.theme().shapes, &self.context.quirks);
            super::push_box_fill(plot_look, plot_box, looks, &mut items);
            super::push_box_border(plot_look, plot_box, looks, &mut items);
        }

        // 2. Concentric N-gon major and minor gridlines.
        if let Some(grid_look) = &chart.gridlines {
            for tick in axis.labels() {
                let frac = (decimal_to_f64(tick) - low) / span;
                if frac <= 0.0 {
                    continue;
                }
                self.push_radar_polygon_stroke(grid_look, (cx, cy), radius * frac, n, &mut items);
            }
        }
        if let Some(minor_look) = &chart.minor_gridlines {
            for tick in axis.minor_labels(chart.scale.minor_unit) {
                let frac = (decimal_to_f64(tick) - low) / span;
                if frac <= 0.0 || frac >= 1.0 {
                    continue;
                }
                self.push_radar_polygon_stroke(minor_look, (cx, cy), radius * frac, n, &mut items);
            }
        }

        // 3. Spokes (`Standard`/`Marker` draw spokes before series; `Filled` draws after fills).
        if radar.style != RadarStyle::Filled {
            self.push_radar_spokes(chart, (cx, cy), radius, n, &mut items);
        }

        // 4. Series polygons (filled or stroked + markers).
        let theme_shapes = &self.shaper.theme().shapes;
        let scheme = &theme_shapes.colors;
        let quirks = self.context.quirks;
        if radar.style == RadarStyle::Filled {
            for (s_idx, series) in chart.series.iter().enumerate() {
                let pts = radar_series_points((cx, cy), radius, (low, span), n, &series.values);
                if pts.len() >= 3 {
                    let mut cmds = Vec::with_capacity(pts.len() + 1);
                    for (i, &p) in pts.iter().enumerate() {
                        if i == 0 {
                            cmds.push(PathCommand::MoveTo(p));
                        } else {
                            cmds.push(PathCommand::LineTo(p));
                        }
                    }
                    cmds.push(PathCommand::Close);
                    if let Some(paint) = self.radar_series_fill_paint(&series.fill) {
                        items.push(paint.layered_item(path(cmds, paint.color)));
                    }
                    if let Some(Some(outline)) = radar.outlines.get(s_idx) {
                        if let Some((rgb, opacity, width)) = outline.line(theme_shapes) {
                            let half = width.div_toward_zero(2);
                            let stroked = stroke::round_outline(&pts, half);
                            if !stroked.is_empty() {
                                let paint = decisions::translucent_paint(&quirks, (rgb, opacity));
                                items.push(paint.layered_item(path(stroked, paint.color)));
                            }
                        }
                    }
                }
            }
            self.push_radar_spokes(chart, (cx, cy), radius, n, &mut items);
        } else {
            let vary_colors = chart
                .vary_points
                .as_ref()
                .filter(|v| v.vary_line && chart.series.len() == 1);
            for (series, look) in chart.series.iter().zip(&radar.looks) {
                let pts = radar_series_points_opt((cx, cy), radius, (low, span), n, &series.values);
                let base_color = series_draw_color(&series.fill);
                let base_paint = base_color
                    .and_then(|c| c.resolve(scheme))
                    .map(|c| decisions::translucent_paint(&quirks, c));
                let stroke_w = look
                    .width
                    .and_then(|w| super::line_width(w, theme_shapes, CHART_STYLE_LINE_STYLES));

                if let (Some(width), Some(base_p)) = (stroke_w, base_paint) {
                    let half = width.div_toward_zero(2);
                    if let Some(vary) = vary_colors {
                        // Word colors each segment `(k-1) -> k` leading into vertex `k` with `color[k]`.
                        for k in 0..n {
                            let prev = (k + n - 1) % n;
                            let (Some(p0), Some(p1)) = (
                                pts.get(prev).copied().flatten(),
                                pts.get(k).copied().flatten(),
                            ) else {
                                continue;
                            };
                            let seg_paint = vary
                                .colors
                                .get(k)
                                .and_then(|c| c.resolve(scheme))
                                .map_or(base_p, |c| decisions::translucent_paint(&quirks, c));
                            let outline = stroke::round_line(&[p0, p1], half);
                            if !outline.is_empty() {
                                items.push(seg_paint.layered_item(path(outline, seg_paint.color)));
                            }
                        }
                    } else {
                        let poly: Vec<Point> = pts.iter().copied().flatten().collect();
                        if poly.len() >= 2 {
                            let outline = stroke::round_outline(&poly, half);
                            if !outline.is_empty() {
                                items.push(base_p.layered_item(path(outline, base_p.color)));
                            }
                        }
                    }
                }

                if let Some(marker) = &look.marker {
                    if let (Some(dc), Some(bp)) = (base_color, base_paint) {
                        for (k, pt) in pts.iter().enumerate() {
                            let Some(pt) = *pt else {
                                continue;
                            };
                            if let Some(vary) = vary_colors
                                && let Some(c) = vary.colors.get(k)
                            {
                                let mut varied_marker = marker.clone();
                                varied_marker.style_color = None;
                                varied_marker.symbol = crate::chart::AUTOMATIC_SYMBOLS
                                    [k % crate::chart::AUTOMATIC_SYMBOLS.len()];
                                let p = c
                                    .resolve(scheme)
                                    .map_or(bp, |rgb| decisions::translucent_paint(&quirks, rgb));
                                items.extend(super::marker_items(
                                    &varied_marker,
                                    pt,
                                    (c, p),
                                    (theme_shapes, &quirks),
                                    &self.device,
                                ));
                            } else {
                                items.extend(super::marker_items(
                                    marker,
                                    pt,
                                    (dc, bp),
                                    (theme_shapes, &quirks),
                                    &self.device,
                                ));
                            }
                        }
                    }
                }
            }
        }

        // 5. Value axis labels along 12 o'clock spoke (right-aligned at `cx - 10.1 pt`).
        if show_vals {
            let val_color = chart
                .value_label_fill
                .as_ref()
                .and_then(|c| c.resolve(&self.shaper.theme().shapes.colors))
                .map_or(Rgb::BLACK, |(rgb, _)| rgb);
            let label_right_x = cx - 10.10;
            for tick in axis.labels() {
                let frac = (decimal_to_f64(tick) - low) / span;
                let y_tick = cy - radius * frac;
                let (text, own_color) = match &chart.value_format {
                    Some(fmt) => written_plain_text(fmt, tick)?,
                    None => (format!("{}", decimal_to_f64(tick)), None),
                };
                let shaped = self.chart_text(&val_props, &text)?;
                let x = pt_len(label_right_x) - shaped.width();
                let baseline = pt_len(y_tick) + val_lines.top - val_lines.line.div_toward_zero(2);
                shaped.push_items(x, baseline, own_color.unwrap_or(val_color), &mut items)?;
            }
        }

        // 6. Category labels radially outside each spoke tip (`gap = R * 2 / 49`).
        if show_cats {
            let cat_props = super::category_props(chart, chart.label_size);
            let cat_color = chart
                .category_label_fill
                .as_ref()
                .and_then(|c| c.resolve(&self.shaper.theme().shapes.colors))
                .map_or(Rgb::BLACK, |(rgb, _)| rgb);
            let gap = radius * (2.0 / 49.0);
            let r_lbl = radius + gap;
            let eps = 1e-4;
            for k in 0..n {
                let Some(text) = category_name_at(chart, k) else {
                    continue;
                };
                if text.is_empty() {
                    continue;
                }
                let theta = spoke_angle(k, n);
                let sin_t = theta.sin();
                let cos_t = theta.cos();
                let ax = cx + r_lbl * sin_t;
                let ay = cy - r_lbl * cos_t;
                let shaped = self.chart_text(&cat_props, &text)?;
                let width = shaped.width();
                let x = if sin_t > eps {
                    pt_len(ax)
                } else if sin_t < -eps {
                    pt_len(ax) - width
                } else {
                    pt_len(ax) - width.div_toward_zero(2)
                };
                let box_h = cat_lines.line
                    + (cat_lines.line - cat_lines.size)
                        .max(Length::ZERO)
                        .div_toward_zero(2);
                let baseline = if sin_t.abs() <= eps && cos_t > 0.0 {
                    pt_len(ay) - (box_h - cat_lines.top)
                } else if sin_t.abs() <= eps && cos_t < 0.0 {
                    pt_len(ay) + cat_lines.top
                } else {
                    pt_len(ay) + cat_lines.top - box_h.div_toward_zero(2)
                };
                shaped.push_items(x, baseline, cat_color, &mut items)?;
            }
        }

        // 7. Data labels on radar series vertices when enabled.
        let mut data_labels = true;
        for series in &chart.series {
            let SeriesLabels::Values(labels) = &series.labels else {
                continue;
            };
            let props = super::labels::data_label_props(labels);
            let Some(dl_lines) = self.lines_of(&props) else {
                data_labels = false;
                continue;
            };
            let dl_color = labels
                .fill
                .as_ref()
                .and_then(|c| c.resolve(&self.shaper.theme().shapes.colors))
                .map_or(Rgb::BLACK, |(rgb, _)| rgb);
            for (k, val) in series.values.iter().take(n).enumerate() {
                let Some(val) = *val else {
                    continue;
                };
                let Some((eff_labels, _, _)) = resolve_point_label(labels, k) else {
                    continue;
                };
                let cat = category_name_at(chart, k);
                let Some((text, own_color)) = format_label_parts(
                    eff_labels,
                    &LabelPoint {
                        series_name: series.name.as_deref(),
                        category_name: cat.as_deref(),
                        category_index: k,
                        value: val,
                        bubble_size: None,
                        percent: None,
                        rich_lines: None,
                    },
                ) else {
                    continue;
                };
                let Some(shaped) = self.chart_text(&props, &text) else {
                    data_labels = false;
                    continue;
                };
                let width = shaped.width();
                let frac = ((decimal_to_f64(val) - low) / span).clamp(0.0, 1.0);
                let theta = spoke_angle(k, n);
                let sin_t = theta.sin();
                let cos_t = theta.cos();
                let r_pt = radius * frac + 10.8;
                let lx = cx + r_pt * sin_t;
                let ly = cy - r_pt * cos_t;
                let eps = 1e-4;
                let x = if sin_t > eps {
                    pt_len(lx)
                } else if sin_t < -eps {
                    pt_len(lx) - width
                } else {
                    pt_len(lx) - width.div_toward_zero(2)
                };
                let baseline = if cos_t > eps {
                    pt_len(ly) - (dl_lines.line - dl_lines.top)
                } else if cos_t < -eps {
                    pt_len(ly) + dl_lines.top
                } else {
                    pt_len(ly) + dl_lines.top - dl_lines.line.div_toward_zero(2)
                };
                if shaped
                    .push_items(x, baseline, own_color.unwrap_or(dl_color), &mut items)
                    .is_none()
                {
                    data_labels = false;
                }
            }
        }

        let (axes_and_legend, extra) = self.radial_chrome(chart, legend_plot, frame);
        items.extend(extra);
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels,
                slice_outlines: true,
                units: UnitParts::ALL,
            },
        ))
    }

    fn radar_max_side_label_width(&mut self, chart: &Columns, n: usize) -> Option<f64> {
        let props = super::category_props(chart, chart.label_size);
        let mut max_w = 0.0_f64;
        for k in 0..n {
            let theta = spoke_angle(k, n);
            if theta.sin().abs() <= 1e-4 {
                continue;
            }
            if let Some(text) = category_name_at(chart, k) {
                let w = self.text_width(&props, &text);
                max_w = max_w.max(len_pt(w));
            }
        }
        Some(max_w)
    }

    fn push_radar_polygon_stroke(
        &self,
        look: &ShapeLook,
        center: (f64, f64),
        r: f64,
        n: usize,
        items: &mut Vec<Item>,
    ) {
        let Some((rgb, opacity, width)) = look.line(&self.shaper.theme().shapes) else {
            return;
        };
        let half = width.div_toward_zero(2);
        let pts: Vec<Point> = (0..n)
            .map(|k| polar_pt(center, r, spoke_angle(k, n)))
            .collect();
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
        let mut cmds = Vec::new();
        for k in 0..n {
            if let (Some(&p0), Some(&p1)) = (pts.get(k), pts.get((k + 1) % n)) {
                if let Some(band) = stroke::band(p0, p1, half) {
                    cmds.extend(band);
                }
            }
        }
        if !cmds.is_empty() {
            items.push(paint.layered_item(path(cmds, paint.color)));
        }
    }

    fn push_radar_spokes(
        &self,
        chart: &Columns,
        center: (f64, f64),
        radius: f64,
        n: usize,
        items: &mut Vec<Item>,
    ) {
        let look = &chart.value_axis;
        let Some((rgb, opacity, width)) = look.line(&self.shaper.theme().shapes) else {
            return;
        };
        let half = width.div_toward_zero(2);
        let origin = Point {
            x: pt_len(center.0),
            y: pt_len(center.1),
        };
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
        let mut cmds = Vec::new();
        for k in 0..n {
            let tip = polar_pt(center, radius, spoke_angle(k, n));
            if let Some(band) = stroke::band(origin, tip, half) {
                cmds.extend(band);
            }
        }
        if !cmds.is_empty() {
            items.push(paint.layered_item(path(cmds, paint.color)));
        }
    }

    fn radar_series_fill_paint(&self, fill: &SeriesFill) -> Option<SolidPaint> {
        let color = series_draw_color(fill)?;
        let resolved = color.resolve(&self.shaper.theme().shapes.colors)?;
        Some(decisions::translucent_paint(&self.context.quirks, resolved))
    }
}

fn series_draw_color(fill: &SeriesFill) -> Option<&DrawColor> {
    match fill {
        SeriesFill::Color(c) => Some(c),
        SeriesFill::BarPoints { base, .. } => match base.as_ref() {
            crate::chart::BarPointFill::Color(c) => Some(c),
            _ => None,
        },
        SeriesFill::Points(v) => v.first(),
        _ => None,
    }
}

fn radar_series_points(
    center: (f64, f64),
    radius: f64,
    (low, span): (f64, f64),
    n: usize,
    values: &[Option<Decimal>],
) -> Vec<Point> {
    (0..n)
        .map(|k| {
            let v = values
                .get(k)
                .copied()
                .flatten()
                .map_or(low, decimal_to_f64);
            let frac = ((v - low) / span).clamp(0.0, 1.0);
            polar_pt(center, radius * frac, spoke_angle(k, n))
        })
        .collect()
}

fn radar_series_points_opt(
    center: (f64, f64),
    radius: f64,
    (low, span): (f64, f64),
    n: usize,
    values: &[Option<Decimal>],
) -> Vec<Option<Point>> {
    (0..n)
        .map(|k| {
            let v = values.get(k).copied().flatten()?;
            let frac = ((decimal_to_f64(v) - low) / span).clamp(0.0, 1.0);
            Some(polar_pt(center, radius * frac, spoke_angle(k, n)))
        })
        .collect()
}

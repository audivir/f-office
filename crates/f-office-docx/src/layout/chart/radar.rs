//! 2-D radar chart layout (`ChartGroup::Radar`, ECMA-376 Part 1, 21.2.2.153): `standard`,
//! `marker`, and `filled` polar charts around N evenly spaced spokes clockwise from 12 o'clock.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::ShapeLook;
use f_office_paint::{Item, PathCommand, Point, Rgb, stroke};
use f_office_units::fixed;
use f_office_units::scale::PERCENT;
use f_office_units::{Edges, Length};

use super::labels::{
    LabelPoint, LineDots, category_name_at, format_label_parts, resolve_point_label,
    written_plain_text,
};
use super::{DrawnParts, LabelLines, UnitParts, ValueAxis, path};
use crate::chart::{
    Columns, Decimal, PlotPlace, RadarGroup, RadarStyle, SeriesFill, SeriesLabels, all_digits,
};
use crate::layout::Layout;
use crate::layout::decisions::{self, SolidPaint};
use crate::params::{
    CHART_RADAR_CATEGORY_GAP, CHART_RADAR_DATA_LABEL_GAP, CHART_RADAR_MIN_SPOKES,
    CHART_RADAR_SIDE_INSET_PAD, CHART_RADAR_TOP_INSET_SHARE, CHART_RADAR_TOP_INSET_TRIM,
    CHART_RADAR_VALUE_LABEL_GAP, CHART_STYLE_LINE_STYLES,
};
use crate::props::RunProps;

const TRIG_EPS: i128 = fixed::UNIT / (PERCENT as i128 * PERCENT as i128);

/// Spoke angle in fixed-point units clockwise from 12 o'clock (`0` = north).
fn spoke_angle(index: usize, count: usize) -> i128 {
    let k = i128::try_from(index).unwrap_or(0);
    let n = i128::try_from(count.max(1)).unwrap_or(1);
    fixed::rounded(k * fixed::FULL_TURN, n)
}

/// Polar point at `(center.x + r * sin(angle), center.y - r * cos(angle))`.
fn polar_pt(center: Point, r: Length, angle: i128) -> Point {
    let [sin, cos] = fixed::sin_cos(angle);
    let r_u = i128::from(r.units());
    let dx = i64::try_from(fixed::product(r_u, sin)).unwrap_or(0);
    let dy = i64::try_from(fixed::product(r_u, cos)).unwrap_or(0);
    Point {
        x: center.x + Length::from_units(dx),
        y: center.y - Length::from_units(dy),
    }
}

/// Maps `val` to a radial distance in `[0, radius]` along `axis`.
fn radial_distance(axis: &ValueAxis, radius: Length, val: Decimal) -> Option<Length> {
    let raw = axis.along((Length::ZERO, radius), val)?;
    Some(raw.clamp(Length::ZERO, radius))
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
        let plot_box = self.radar_plot_box(chart, pie_plot_box, cat_lines, show_cats, n);
        let center = Point {
            x: plot_box.left + plot_box.width().div_toward_zero(2),
            y: plot_box.top + plot_box.height().div_toward_zero(2),
        };
        let radius = plot_box.width().min(plot_box.height()).div_toward_zero(2);
        if radius <= Length::ZERO {
            return None;
        }
        let max_steps = radius
            .units()
            .div_euclid(val_lines.line.units().max(1))
            .max(1);
        let axis = ValueAxis::for_chart(chart, max_steps)?;

        let mut items = Vec::new();
        self.push_radar_body(
            chart,
            radar,
            &axis,
            (plot_box, center, radius, n),
            &mut items,
        );
        self.push_radar_labels(
            chart,
            &axis,
            (show_vals, show_cats, &val_props, val_lines, cat_lines),
            (center, radius, n),
            &mut items,
        )?;
        let data_labels =
            self.push_radar_data_labels(chart, &axis, (center, radius, n), &mut items);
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

    fn push_radar_body(
        &self,
        chart: &Columns,
        radar: &RadarGroup,
        axis: &ValueAxis,
        (plot_box, center, radius, n): (Edges<Length>, Point, Length, usize),
        items: &mut Vec<Item>,
    ) {
        if let Some(plot_look) = chart.plot_area_look.as_deref() {
            let looks = (&self.shaper.theme().shapes, &self.context.quirks);
            super::push_box_fill(plot_look, plot_box, looks, items);
            super::push_box_border(plot_look, plot_box, looks, items);
        }
        self.push_radar_gridlines(chart, axis, (center, radius, n), items);
        if radar.style == RadarStyle::Filled {
            self.push_radar_filled_series(chart, radar, axis, (center, radius, n), items);
            self.push_radar_spokes(chart, (center, radius, n), items);
        } else {
            self.push_radar_spokes(chart, (center, radius, n), items);
            self.push_radar_line_series(chart, radar, axis, (center, radius, n), items);
        }
    }

    fn push_radar_labels(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        (show_vals, show_cats, val_props, val_lines, cat_lines): (
            bool,
            bool,
            &RunProps,
            LabelLines,
            LabelLines,
        ),
        (center, radius, n): (Point, Length, usize),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        if show_vals {
            self.push_radar_value_labels(
                chart,
                axis,
                (val_props, val_lines),
                (center, radius),
                items,
            )?;
        }
        if show_cats {
            self.push_radar_category_labels(chart, cat_lines, (center, radius, n), items)?;
        }
        Some(())
    }

    fn radar_plot_box(
        &mut self,
        chart: &Columns,
        pie_plot_box: Edges<Length>,
        cat_lines: LabelLines,
        show_cats: bool,
        n: usize,
    ) -> Edges<Length> {
        if chart.plot_place != PlotPlace::Automatic {
            let side = pie_plot_box.width().min(pie_plot_box.height());
            let cx = pie_plot_box.left + pie_plot_box.width().div_toward_zero(2);
            let cy = pie_plot_box.top + pie_plot_box.height().div_toward_zero(2);
            let r = side.div_toward_zero(2);
            return Edges {
                left: cx - r,
                top: cy - r,
                right: cx + r,
                bottom: cy + r,
            };
        }
        let v_inset = if show_cats {
            let (num, den) = CHART_RADAR_TOP_INSET_SHARE;
            let raw = cat_lines.line.units() * num / den - CHART_RADAR_TOP_INSET_TRIM.units();
            Length::from_units(raw.max(0))
        } else {
            Length::ZERO
        };
        let h_inset = if show_cats {
            self.radar_max_side_label_width(chart, n) + CHART_RADAR_SIDE_INSET_PAD
        } else {
            Length::ZERO
        };
        let avail_top = pie_plot_box.top + v_inset;
        let avail_bot = pie_plot_box.bottom - v_inset;
        let avail_h = (avail_bot - avail_top).max(Length::from_units(1));
        let avail_w = (pie_plot_box.width() - h_inset * 2).max(Length::from_units(1));
        let r = avail_h.min(avail_w).div_toward_zero(2);
        let cx = pie_plot_box.left + pie_plot_box.width().div_toward_zero(2);
        let cy = avail_top + (avail_bot - avail_top).div_toward_zero(2);
        Edges {
            left: cx - r,
            top: cy - r,
            right: cx + r,
            bottom: cy + r,
        }
    }

    fn push_radar_gridlines(
        &self,
        chart: &Columns,
        axis: &ValueAxis,
        (center, radius, n): (Point, Length, usize),
        items: &mut Vec<Item>,
    ) {
        if let Some(grid_look) = &chart.gridlines {
            for tick in axis.labels() {
                if let Some(r) = radial_distance(axis, radius, tick)
                    && r > Length::ZERO
                {
                    self.push_radar_polygon_stroke(grid_look, center, r, n, items);
                }
            }
        }
        if let Some(minor_look) = &chart.minor_gridlines {
            for tick in axis.minor_labels(chart.scale.minor_unit) {
                if let Some(r) = radial_distance(axis, radius, tick)
                    && r > Length::ZERO
                    && r < radius
                {
                    self.push_radar_polygon_stroke(minor_look, center, r, n, items);
                }
            }
        }
    }

    fn push_radar_filled_series(
        &self,
        chart: &Columns,
        radar: &RadarGroup,
        axis: &ValueAxis,
        (center, radius, n): (Point, Length, usize),
        items: &mut Vec<Item>,
    ) {
        let theme_shapes = &self.shaper.theme().shapes;
        let quirks = self.context.quirks;
        for (s_idx, series) in chart.series.iter().enumerate() {
            let pts = radar_series_points(center, radius, axis, n, &series.values);
            if pts.len() < CHART_RADAR_MIN_SPOKES {
                continue;
            }
            let cmds = closed_polygon_commands(&pts);
            if let Some(paint) = self.radar_series_fill_paint(&series.fill) {
                items.push(paint.layered_item(path(cmds, paint.color)));
            }
            if let Some(Some(outline)) = radar.outlines.get(s_idx)
                && let Some((rgb, opacity, width)) = outline.line(theme_shapes)
            {
                let stroked = stroke::round_outline(&pts, width.div_toward_zero(2));
                if !stroked.is_empty() {
                    let paint = decisions::translucent_paint(&quirks, (rgb, opacity));
                    items.push(paint.layered_item(path(stroked, paint.color)));
                }
            }
        }
    }

    fn push_radar_line_series(
        &self,
        chart: &Columns,
        radar: &RadarGroup,
        axis: &ValueAxis,
        (center, radius, n): (Point, Length, usize),
        items: &mut Vec<Item>,
    ) {
        let theme_shapes = &self.shaper.theme().shapes;
        let scheme = &theme_shapes.colors;
        let quirks = self.context.quirks;
        let vary_colors = chart
            .vary_points
            .as_ref()
            .filter(|v| v.vary_line && chart.series.len() == 1);
        for (series, look) in chart.series.iter().zip(&radar.looks) {
            let pts = radar_series_points_opt(center, radius, axis, n, &series.values);
            let base_color = series_draw_color(&series.fill);
            let base_paint = base_color
                .and_then(|c| c.resolve(scheme))
                .map(|c| decisions::translucent_paint(&quirks, c));
            let stroke_w = look
                .width
                .and_then(|w| super::line_width(w, theme_shapes, CHART_STYLE_LINE_STYLES));
            if let (Some(width), Some(base_p)) = (stroke_w, base_paint) {
                self.push_radar_stroke(&pts, width.div_toward_zero(2), base_p, vary_colors, items);
            }
            if let (Some(marker), Some(dc), Some(bp)) = (&look.marker, base_color, base_paint) {
                self.push_radar_markers(&pts, marker, (dc, bp), vary_colors, items);
            }
        }
    }

    fn push_radar_stroke(
        &self,
        pts: &[Option<Point>],
        half: Length,
        base_p: SolidPaint,
        vary_colors: Option<&crate::chart::VaryPoints>,
        items: &mut Vec<Item>,
    ) {
        let n = pts.len();
        if let Some(vary) = vary_colors {
            let scheme = &self.shaper.theme().shapes.colors;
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
                    .map_or(base_p, |c| {
                        decisions::translucent_paint(&self.context.quirks, c)
                    });
                let outline = stroke::round_line(&[p0, p1], half);
                if !outline.is_empty() {
                    items.push(seg_paint.layered_item(path(outline, seg_paint.color)));
                }
            }
            return;
        }
        let poly: Vec<Point> = pts.iter().copied().flatten().collect();
        if poly.len() >= 2 {
            let outline = stroke::round_outline(&poly, half);
            if !outline.is_empty() {
                items.push(base_p.layered_item(path(outline, base_p.color)));
            }
        }
    }

    fn push_radar_markers(
        &self,
        pts: &[Option<Point>],
        marker: &crate::chart::Marker,
        (dc, bp): (&DrawColor, SolidPaint),
        vary_colors: Option<&crate::chart::VaryPoints>,
        items: &mut Vec<Item>,
    ) {
        let theme_shapes = &self.shaper.theme().shapes;
        let quirks = &self.context.quirks;
        for (k, pt) in pts.iter().enumerate() {
            let Some(pt) = *pt else {
                continue;
            };
            if let Some(vary) = vary_colors
                && let Some(c) = vary.colors.get(k)
            {
                let mut varied = marker.clone();
                varied.style_color = None;
                varied.symbol = crate::chart::automatic_symbol(k);
                let p = c
                    .resolve(&theme_shapes.colors)
                    .map_or(bp, |rgb| decisions::translucent_paint(quirks, rgb));
                items.extend(super::marker_items(
                    &varied,
                    pt,
                    (c, p),
                    (theme_shapes, quirks),
                    &self.device,
                ));
            } else {
                items.extend(super::marker_items(
                    marker,
                    pt,
                    (dc, bp),
                    (theme_shapes, quirks),
                    &self.device,
                ));
            }
        }
    }

    fn push_radar_value_labels(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        (val_props, val_lines): (&RunProps, LabelLines),
        (center, radius): (Point, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let val_color = chart
            .value_label_fill
            .as_ref()
            .and_then(|c| c.resolve(&self.shaper.theme().shapes.colors))
            .map_or(Rgb::BLACK, |(rgb, _)| rgb);
        let right_x = center.x - CHART_RADAR_VALUE_LABEL_GAP;
        for tick in axis.labels() {
            let dist = radial_distance(axis, radius, tick)?;
            let y_tick = center.y - dist;
            let (text, own_color) = match &chart.value_format {
                Some(fmt) => written_plain_text(fmt, tick)?,
                None => (all_digits(tick), None),
            };
            let shaped = self.chart_text(val_props, &text)?;
            let x = right_x - shaped.width();
            let baseline = y_tick + val_lines.top - val_lines.line.div_toward_zero(2);
            shaped.push_items(x, baseline, own_color.unwrap_or(val_color), items)?;
        }
        Some(())
    }

    fn push_radar_category_labels(
        &mut self,
        chart: &Columns,
        cat_lines: LabelLines,
        (center, radius, n): (Point, Length, usize),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let cat_props = super::category_props(chart, chart.label_size);
        let cat_color = chart
            .category_label_fill
            .as_ref()
            .and_then(|c| c.resolve(&self.shaper.theme().shapes.colors))
            .map_or(Rgb::BLACK, |(rgb, _)| rgb);
        let (gap_num, gap_den) = CHART_RADAR_CATEGORY_GAP;
        let gap = Length::from_units(radius.units() * gap_num / gap_den);
        let r_lbl = radius + gap;
        let eps = TRIG_EPS;
        let box_h = cat_lines.line
            + (cat_lines.line - cat_lines.size)
                .max(Length::ZERO)
                .div_toward_zero(2);
        for k in 0..n {
            let Some(text) = category_name_at(chart, k).filter(|t| !t.is_empty()) else {
                continue;
            };
            let angle = spoke_angle(k, n);
            let [sin, cos] = fixed::sin_cos(angle);
            let anchor = polar_pt(center, r_lbl, angle);
            let shaped = self.chart_text(&cat_props, text)?;
            let width = shaped.width();
            let x = if sin > eps {
                anchor.x
            } else if sin < -eps {
                anchor.x - width
            } else {
                anchor.x - width.div_toward_zero(2)
            };
            let baseline = if sin.abs() <= eps && cos > 0 {
                anchor.y - (box_h - cat_lines.top)
            } else if sin.abs() <= eps && cos < 0 {
                anchor.y + cat_lines.top
            } else {
                anchor.y + cat_lines.top - box_h.div_toward_zero(2)
            };
            shaped.push_items(x, baseline, cat_color, items)?;
        }
        Some(())
    }

    fn push_radar_data_labels(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        (center, radius, n): (Point, Length, usize),
        items: &mut Vec<Item>,
    ) -> bool {
        let mut ok = true;
        for series in &chart.series {
            let SeriesLabels::Values(labels) = &series.labels else {
                continue;
            };
            let props = super::labels::data_label_props(labels);
            let Some(dl_lines) = self.lines_of(&props) else {
                ok = false;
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
                if !self.push_one_radar_data_label(
                    chart,
                    (series, labels, &props, dl_lines, dl_color),
                    (k, val, axis, center, radius, n),
                    items,
                ) {
                    ok = false;
                }
            }
        }
        ok
    }

    fn push_one_radar_data_label(
        &mut self,
        chart: &Columns,
        (series, labels, props, dl_lines, dl_color): (
            &crate::chart::Series,
            &crate::chart::DataLabelText,
            &RunProps,
            LabelLines,
            Rgb,
        ),
        (k, val, axis, center, radius, n): (usize, Decimal, &ValueAxis, Point, Length, usize),
        items: &mut Vec<Item>,
    ) -> bool {
        let Some((eff_labels, _, _)) = resolve_point_label(labels, k) else {
            return true;
        };
        let cat = category_name_at(chart, k);
        let Some((text, own_color)) = format_label_parts(
            eff_labels,
            &LabelPoint {
                series_name: series.name.as_deref(),
                category_name: cat,
                category_index: k,
                value: val,
                bubble_size: None,
                percent: None,
                rich_lines: None,
            },
        ) else {
            return true;
        };
        let Some(shaped) = self.chart_text(props, &text) else {
            return false;
        };
        let mut reached = LineDots::default();
        let shaped = self.boxed_steps(shaped, &mut reached);
        let Some(dist) = radial_distance(axis, radius, val) else {
            return true;
        };
        let angle = spoke_angle(k, n);
        let [sin, cos] = fixed::sin_cos(angle);
        let anchor = polar_pt(center, dist + CHART_RADAR_DATA_LABEL_GAP, angle);
        let eps = TRIG_EPS;
        let width = shaped.width();
        let x = if sin > eps {
            anchor.x
        } else if sin < -eps {
            anchor.x - width
        } else {
            anchor.x - self.boxed_half(width, &reached)
        };
        let baseline = if cos > eps {
            anchor.y - (dl_lines.line - dl_lines.top)
        } else if cos < -eps {
            anchor.y + dl_lines.top
        } else {
            anchor.y + dl_lines.top - dl_lines.line.div_toward_zero(2)
        };
        shaped
            .push_items(x, baseline, own_color.unwrap_or(dl_color), items)
            .is_some()
    }

    fn radar_max_side_label_width(&mut self, chart: &Columns, n: usize) -> Length {
        let props = super::category_props(chart, chart.label_size);
        let eps = TRIG_EPS;
        let mut max_w = Length::ZERO;
        for k in 0..n {
            let [sin, _] = fixed::sin_cos(spoke_angle(k, n));
            if sin.abs() <= eps {
                continue;
            }
            if let Some(text) = category_name_at(chart, k) {
                max_w = max_w.max(self.text_width(&props, text));
            }
        }
        max_w
    }

    fn push_radar_polygon_stroke(
        &self,
        look: &ShapeLook,
        center: Point,
        r: Length,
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
            if let (Some(&p0), Some(&p1)) = (pts.get(k), pts.get((k + 1) % n))
                && let Some(band) = stroke::band(p0, p1, half)
            {
                cmds.extend(band);
            }
        }
        if !cmds.is_empty() {
            items.push(paint.layered_item(path(cmds, paint.color)));
        }
    }

    fn push_radar_spokes(
        &self,
        chart: &Columns,
        (center, radius, n): (Point, Length, usize),
        items: &mut Vec<Item>,
    ) {
        let Some((rgb, opacity, width)) = chart.value_axis.line(&self.shaper.theme().shapes) else {
            return;
        };
        let half = width.div_toward_zero(2);
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
        let mut cmds = Vec::new();
        for k in 0..n {
            let tip = polar_pt(center, radius, spoke_angle(k, n));
            if let Some(band) = stroke::band(center, tip, half) {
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

fn closed_polygon_commands(pts: &[Point]) -> Vec<PathCommand> {
    let mut cmds = Vec::with_capacity(pts.len() + 1);
    for (i, &p) in pts.iter().enumerate() {
        if i == 0 {
            cmds.push(PathCommand::MoveTo(p));
        } else {
            cmds.push(PathCommand::LineTo(p));
        }
    }
    cmds.push(PathCommand::Close);
    cmds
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
    center: Point,
    radius: Length,
    axis: &ValueAxis,
    n: usize,
    values: &[Option<Decimal>],
) -> Vec<Point> {
    (0..n)
        .filter_map(|k| {
            let v = values.get(k).copied().flatten()?;
            let dist = radial_distance(axis, radius, v)?;
            Some(polar_pt(center, dist, spoke_angle(k, n)))
        })
        .collect()
}

fn radar_series_points_opt(
    center: Point,
    radius: Length,
    axis: &ValueAxis,
    n: usize,
    values: &[Option<Decimal>],
) -> Vec<Option<Point>> {
    (0..n)
        .map(|k| {
            let v = values.get(k).copied().flatten()?;
            let dist = radial_distance(axis, radius, v)?;
            Some(polar_pt(center, dist, spoke_angle(k, n)))
        })
        .collect()
}

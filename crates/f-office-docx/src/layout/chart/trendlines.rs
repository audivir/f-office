//! Layout, OLS regression fitting, automatic axis-range contribution, and painting of chart
//! trendlines (`<c:trendline>`) and trendline equation / R² labels (`<c:trendlineLbl>`).

use std::fmt::Write as _;

use f_office_drawingml::shape::ShapeLook;
use f_office_paint::{Group, GroupClip, Item, Point, Rgb, stroke};
use f_office_units::scale::{
    DRAWING_WHOLE, HALF_POINTS_PER_POINT, PERCENT, TENTHS, THOUSANDTHS_DIGITS,
};
use f_office_units::{Edges, Length};

use super::labels::ChartText;
use super::trendline_math::{Fixed, compute_r_squared, fit_polynomial};
use super::{Across, BarDirection, Layout, ValueAxis, path};
use crate::chart::{
    ChartGroup, Columns, Decimal, Series, Trendline, TrendlineLabel, TrendlineRichRun,
    TrendlineType,
};
use crate::params::{CHART_DATA_LABEL_GAP, CHART_DATA_LABEL_INSETS};
use crate::props::RunProps;

/// Number of evenly spaced curve samples for non-linear trendlines (`poly`, `exp`, `log`, `power`).
const CURVE_SAMPLES: i64 = PERCENT;
/// DrawingML subscript/superscript font scale numerator (`2 / 3`).
const SCRIPT_SCALE_NUM: i64 = 2;

fn script_scale_den() -> i64 {
    i64::try_from(THOUSANDTHS_DIGITS).unwrap_or(1)
}

fn superscript_baseline() -> i64 {
    DRAWING_WHOLE * script_scale_den() / TENTHS
}

/// Fitted regression model ready to evaluate, sample, and format.
#[derive(Clone, Debug)]
pub(super) struct FittedTrendline {
    kind: TrendlineType,
    coeffs: Vec<Fixed>,
    r_squared: Option<Fixed>,
    samples: Vec<(Fixed, Fixed)>,
}

impl FittedTrendline {
    fn eval(&self, x: Fixed) -> Option<Fixed> {
        match self.kind {
            TrendlineType::Linear | TrendlineType::Poly { .. } => eval_poly(&self.coeffs, x),
            TrendlineType::Exp | TrendlineType::Log | TrendlineType::Power => {
                let (first, second) = (*self.coeffs.first()?, *self.coeffs.get(1)?);
                eval_nonlinear(self.kind, (first, second), x)
            }
            TrendlineType::MovingAvg { .. } => None,
        }
    }

    /// Automatic equation and/or R² lines formatted like Excel/Word.
    fn auto_lines(&self, disp_eq: bool, disp_rsqr: bool) -> Vec<Vec<TrendlineRichRun>> {
        let mut lines = Vec::new();
        if disp_eq && let Some(eq_runs) = self.equation_runs() {
            lines.push(eq_runs);
        }
        if disp_rsqr && let Some(r2) = self.r_squared {
            lines.push(vec![plain_run(format!("R\u{00B2} = {}", r2.format_sig()))]);
        }
        lines
    }

    fn equation_runs(&self) -> Option<Vec<TrendlineRichRun>> {
        match self.kind {
            TrendlineType::Linear => {
                let b = *self.coeffs.first()?;
                let a = *self.coeffs.get(1)?;
                let mut text = format!("y = {}x", a.format_sig());
                append_signed_term(&mut text, b, "");
                Some(vec![plain_run(text)])
            }
            TrendlineType::Poly { .. } => Some(poly_equation_runs(&self.coeffs)),
            TrendlineType::Exp => {
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                Some(vec![
                    plain_run(format!("y = {}e", c.format_sig())),
                    sup_run(format!("{}x", b.format_sig())),
                ])
            }
            TrendlineType::Log => {
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                let mut text = format!("y = {}ln(x)", c.format_sig());
                append_signed_term(&mut text, b, "");
                Some(vec![plain_run(text)])
            }
            TrendlineType::Power => {
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                Some(vec![
                    plain_run(format!("y = {}x", c.format_sig())),
                    sup_run(b.format_sig()),
                ])
            }
            TrendlineType::MovingAvg { .. } => None,
        }
    }
}

fn eval_poly(coeffs: &[Fixed], x: Fixed) -> Option<Fixed> {
    let mut acc = Fixed::ZERO;
    for &c in coeffs.iter().rev() {
        acc = acc.mul(x)?.add(c)?;
    }
    Some(acc)
}

fn eval_nonlinear(kind: TrendlineType, (first, second): (Fixed, Fixed), x: Fixed) -> Option<Fixed> {
    match kind {
        TrendlineType::Exp => second.mul(first.mul(x)?.exp()?),
        TrendlineType::Log => second.mul(x.ln()?)?.add(first),
        TrendlineType::Power => second.mul(first.mul(x.ln()?)?.exp()?),
        _ => None,
    }
}

fn plain_run(text: String) -> TrendlineRichRun {
    TrendlineRichRun {
        text,
        font: None,
        size: None,
        bold: None,
        italic: None,
        baseline: 0,
        fill: None,
    }
}

fn sup_run(text: String) -> TrendlineRichRun {
    TrendlineRichRun {
        text,
        font: None,
        size: None,
        bold: None,
        italic: None,
        baseline: superscript_baseline(),
        fill: None,
    }
}

fn append_signed_term(out: &mut String, val: Fixed, suffix: &str) {
    if val.is_tiny() {
        return;
    }
    if val >= Fixed::ZERO {
        let _ = write!(out, " + {}{suffix}", val.format_sig());
    } else if let Some(neg) = val.neg() {
        let _ = write!(out, " - {}{suffix}", neg.format_sig());
    }
}

fn poly_equation_runs(coeffs: &[Fixed]) -> Vec<TrendlineRichRun> {
    let mut runs: Vec<TrendlineRichRun> = Vec::new();
    let mut first = true;
    for (power, &c) in coeffs.iter().enumerate().rev() {
        if c.is_tiny() && !(first && power == 0) {
            continue;
        }
        let prefix = if first {
            if c < Fixed::ZERO { "y = -" } else { "y = " }
        } else if c < Fixed::ZERO {
            " - "
        } else {
            " + "
        };
        first = false;
        let mag = c.abs().format_sig();
        match power {
            0 => runs.push(plain_run(format!("{prefix}{mag}"))),
            1 => runs.push(plain_run(format!("{prefix}{mag}x"))),
            p => {
                runs.push(plain_run(format!("{prefix}{mag}x")));
                runs.push(sup_run(p.to_string()));
            }
        }
    }
    runs
}

fn series_points(series: &Series, x_values: Option<&[Decimal]>) -> Vec<(Fixed, Fixed)> {
    match x_values {
        Some(xs) => xs
            .iter()
            .zip(&series.values)
            .filter_map(|(&x, &y)| Some((Fixed::from_decimal(x)?, Fixed::from_decimal(y?)?)))
            .collect(),
        None => series
            .values
            .iter()
            .enumerate()
            .filter_map(|(i, &y)| Some((Fixed::from_usize(i + 1)?, Fixed::from_decimal(y?)?)))
            .collect(),
    }
}

fn fit_moving_average(pts: &[(Fixed, Fixed)], period: u32) -> Option<FittedTrendline> {
    let p = usize::try_from(period).ok()?.max(2);
    if pts.len() < p {
        return None;
    }
    let denom = Fixed::from_usize(p)?;
    let mut samples = Vec::with_capacity(pts.len() + 1 - p);
    for window in pts.windows(p) {
        let mut sum = Fixed::ZERO;
        for &(_, y) in window {
            sum = sum.add(y)?;
        }
        let x = window.last()?.0;
        samples.push((x, sum.div(denom)?));
    }
    Some(FittedTrendline {
        kind: TrendlineType::MovingAvg { period },
        coeffs: Vec::new(),
        r_squared: None,
        samples,
    })
}

fn plotted_domain(
    pts: &[(Fixed, Fixed)],
    is_category: bool,
    tl: &Trendline,
) -> Option<(Fixed, Fixed)> {
    let x_min = pts.iter().map(|&(x, _)| x).min()?;
    let x_max = pts.iter().map(|&(x, _)| x).max()?;
    let fwd = Fixed::from_decimal(tl.forward)?.max(Fixed::ZERO);
    let bwd = Fixed::from_decimal(tl.backward)?.max(Fixed::ZERO);
    let raw_start = x_min.sub(bwd)?;
    let x_start = if is_category {
        raw_start.max(Fixed::HALF)
    } else {
        raw_start
    };
    let x_end = x_max.add(fwd)?;
    (x_end > x_start).then_some((x_start, x_end))
}

/// Fits `tl` against `series` (and optional scatter `x_values`) and samples its plotted curve.
pub(super) fn fit_trendline(
    series: &Series,
    x_values: Option<&[Decimal]>,
    tl: &Trendline,
) -> Option<FittedTrendline> {
    let pts = series_points(series, x_values);
    if pts.len() < 2 {
        return None;
    }
    if let TrendlineType::MovingAvg { period } = tl.kind {
        return fit_moving_average(&pts, period);
    }
    let (x_start, x_end) = plotted_domain(&pts, x_values.is_none(), tl)?;
    let intercept = match tl.intercept {
        Some(d) => Some(Fixed::from_decimal(d)?),
        None => None,
    };
    let coeffs = fit_model_coeffs(&pts, tl.kind, intercept)?;
    let mut fitted = FittedTrendline {
        kind: tl.kind,
        coeffs,
        r_squared: None,
        samples: Vec::new(),
    };
    fitted.r_squared = compute_r_squared(&pts, |x| fitted.eval(x));
    fitted.samples = sample_curve(&fitted, x_start, x_end)?;
    Some(fitted)
}

fn sample_curve(
    fitted: &FittedTrendline,
    x_start: Fixed,
    x_end: Fixed,
) -> Option<Vec<(Fixed, Fixed)>> {
    let count = if fitted.kind == TrendlineType::Linear {
        1
    } else {
        usize::try_from(CURVE_SAMPLES).ok()?
    };
    let span = x_end.sub(x_start)?;
    let denom = Fixed::from_usize(count)?;
    let mut samples = Vec::with_capacity(count + 1);
    for step in 0..=count {
        let frac = Fixed::from_usize(step)?.div(denom)?;
        let x = x_start.add(span.mul(frac)?)?;
        if let Some(y) = fitted.eval(x) {
            samples.push((x, y));
        }
    }
    (samples.len() >= 2).then_some(samples)
}

fn fit_model_coeffs(
    pts: &[(Fixed, Fixed)],
    kind: TrendlineType,
    intercept: Option<Fixed>,
) -> Option<Vec<Fixed>> {
    match kind {
        TrendlineType::Linear => fit_polynomial(pts, 1, intercept),
        TrendlineType::Poly { order } => fit_polynomial(pts, usize::from(order), intercept),
        TrendlineType::Exp => {
            let log_pts: Vec<(Fixed, Fixed)> = pts
                .iter()
                .filter_map(|&(x, y)| Some((x, y.ln()?)))
                .collect();
            let log_int = intercept.and_then(Fixed::ln);
            let lin = fit_polynomial(&log_pts, 1, log_int)?;
            Some(vec![*lin.get(1)?, lin.first()?.exp()?])
        }
        TrendlineType::Log => {
            let log_pts: Vec<(Fixed, Fixed)> = pts
                .iter()
                .filter_map(|&(x, y)| Some((x.ln()?, y)))
                .collect();
            let lin = fit_polynomial(&log_pts, 1, None)?;
            Some(vec![*lin.first()?, *lin.get(1)?])
        }
        TrendlineType::Power => {
            let log_pts: Vec<(Fixed, Fixed)> = pts
                .iter()
                .filter_map(|&(x, y)| Some((x.ln()?, y.ln()?)))
                .collect();
            let lin = fit_polynomial(&log_pts, 1, None)?;
            Some(vec![*lin.get(1)?, lin.first()?.exp()?])
        }
        TrendlineType::MovingAvg { .. } => None,
    }
}

/// Extreme values `(min, max)` contributed by every trendline in `trendlines` to an automatic
/// value axis.
pub(super) fn trendline_axis_values(
    series: &[Series],
    x_values: Option<&[Vec<Decimal>]>,
    trendlines: &[Vec<Trendline>],
) -> Vec<Decimal> {
    let mut out = Vec::new();
    for (idx, (ser, tls)) in series.iter().zip(trendlines).enumerate() {
        let xs = x_values.and_then(|all| all.get(idx)).map(Vec::as_slice);
        for tl in tls {
            let Some(fitted) = fit_trendline(ser, xs, tl) else {
                continue;
            };
            if let Some(lo) = fitted.samples.iter().map(|&(_, y)| y).min()
                && let Some(d) = lo.to_decimal()
            {
                out.push(d);
            }
            if let Some(hi) = fitted.samples.iter().map(|&(_, y)| y).max()
                && let Some(d) = hi.to_decimal()
            {
                out.push(d);
            }
        }
    }
    out
}

/// Maps data `(x, y)` into page coordinates inside `plot`.
fn map_point(
    (x, y): (Fixed, Fixed),
    (axis, across, mid_cat, total_cats): (&ValueAxis, Across<'_>, bool, usize),
    (plot, direction): (Edges<Length>, BarDirection),
) -> Option<Point> {
    let val_pos = axis.along_unclamped(direction.values(plot), y.to_decimal()?)?;
    let across_pos = match across {
        Across::Values(x_axis, _) => {
            x_axis.along_unclamped((plot.left, plot.right), x.to_decimal()?)?
        }
        Across::Bands => map_category_x(x, mid_cat, total_cats, plot, direction)?,
    };
    Some(match direction {
        BarDirection::Up => Point {
            x: across_pos,
            y: val_pos,
        },
        BarDirection::Right => Point {
            x: val_pos,
            y: across_pos,
        },
    })
}

fn map_category_x(
    x: Fixed,
    mid_cat: bool,
    total_cats: usize,
    plot: Edges<Length>,
    direction: BarDirection,
) -> Option<Length> {
    let (from, to) = match direction {
        BarDirection::Up => (plot.left, plot.right),
        BarDirection::Right => (plot.bottom, plot.top),
    };
    let frac = if mid_cat && total_cats > 1 {
        x.sub(Fixed::ONE)?.div(Fixed::from_usize(total_cats - 1)?)?
    } else {
        x.sub(Fixed::HALF)?
            .div(Fixed::from_usize(total_cats.max(1))?)?
    };
    let offset = scale_fixed_length(to - from, frac)?;
    Some(from + offset)
}

fn scale_fixed_length(span: Length, frac: Fixed) -> Option<Length> {
    let span_fixed = Fixed::from_i64(span.units())?;
    let scaled = span_fixed.mul(frac)?;
    let half = Fixed::HALF.raw();
    let one = Fixed::ONE.raw();
    let units = if scaled.raw() >= 0 {
        scaled.raw().checked_add(half)? / one
    } else {
        scaled.raw().checked_sub(half)? / one
    };
    Some(Length::from_units(i64::try_from(units).ok()?))
}

fn trendline_stroke_item(
    points: &[Point],
    look: &ShapeLook,
    plot: Edges<Length>,
    theme: &f_office_drawingml::theme::ShapeTheme,
    quirks: &crate::quirks::Quirks,
) -> Option<Item> {
    if points.len() < 2 {
        return None;
    }
    let (rgb, alpha, width) = look.line(theme)?;
    let paint = crate::layout::decisions::translucent_paint(quirks, (rgb, alpha));
    let half = width.div_toward_zero(2);
    let commands = stroke::round_line(points, half);
    let line = paint.layered_item(path(commands, paint.color));
    let clip = GroupClip::rect(plot.left, plot.top, plot.width(), plot.height());
    Some(Item::Group(Group::of_page(vec![line], clip)))
}

struct PlotMapping<'a> {
    axis: &'a ValueAxis,
    across: Across<'a>,
    mid_cat: bool,
    total_cats: usize,
    plot: Edges<Length>,
    frame: Edges<Length>,
    direction: BarDirection,
}

impl Layout<'_> {
    /// Emits trendline curves (clipped to `plot`) and trendline equation/R² labels for `chart`.
    pub(super) fn chart_trendlines(
        &mut self,
        chart: &Columns,
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        (plot, frame, direction): (Edges<Length>, Edges<Length>, BarDirection),
    ) -> (Vec<Item>, Vec<Item>) {
        if chart.series_trendlines.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let scatter_xs = match &chart.group {
            ChartGroup::Scatter { x_values, .. } => Some(x_values.as_slice()),
            ChartGroup::Bubble(b) => Some(b.x_values.as_slice()),
            _ => None,
        };
        let mid_cat = chart.category_cross().both_mid();
        let secondary_start = if chart.secondary_axis.is_some() {
            chart.group.secondary_start().unwrap_or(chart.series.len())
        } else {
            chart.series.len()
        };
        let mut strokes = Vec::new();
        let mut labels = Vec::new();
        for (idx, (ser, tls)) in chart
            .series
            .iter()
            .zip(&chart.series_trendlines)
            .enumerate()
        {
            let mapping = PlotMapping {
                axis: if idx >= secondary_start {
                    secondary.unwrap_or(axis)
                } else {
                    axis
                },
                across,
                mid_cat,
                total_cats: chart.categories,
                plot,
                frame,
                direction,
            };
            let xs = scatter_xs.and_then(|all| all.get(idx)).map(Vec::as_slice);
            self.emit_series_trendlines(ser, xs, tls, &mapping, (&mut strokes, &mut labels));
        }
        (strokes, labels)
    }

    fn emit_series_trendlines(
        &mut self,
        ser: &Series,
        xs: Option<&[Decimal]>,
        tls: &[Trendline],
        mapping: &PlotMapping<'_>,
        (strokes, labels): (&mut Vec<Item>, &mut Vec<Item>),
    ) {
        for tl in tls {
            let Some(fitted) = fit_trendline(ser, xs, tl) else {
                continue;
            };
            let pts: Vec<Point> = fitted
                .samples
                .iter()
                .filter_map(|&p| {
                    map_point(
                        p,
                        (
                            mapping.axis,
                            mapping.across,
                            mapping.mid_cat,
                            mapping.total_cats,
                        ),
                        (mapping.plot, mapping.direction),
                    )
                })
                .collect();
            if let Some(look) = &tl.look
                && let Some(item) = trendline_stroke_item(
                    &pts,
                    look,
                    mapping.plot,
                    &self.shaper.theme().shapes,
                    &self.context.quirks,
                )
            {
                strokes.push(item);
            }
            if let (Some(lbl), Some(&end_pt)) = (&tl.label, pts.last()) {
                self.push_trendline_label(&fitted, tl, lbl, (end_pt, mapping.frame), labels);
            }
        }
    }

    fn push_trendline_label(
        &mut self,
        fitted: &FittedTrendline,
        tl: &Trendline,
        lbl: &TrendlineLabel,
        (end_pt, frame): (Point, Edges<Length>),
        items: &mut Vec<Item>,
    ) {
        let rich_lines = match &lbl.rich_lines {
            Some(explicit) => explicit.clone(),
            None => fitted.auto_lines(tl.disp_eq, tl.disp_rsqr),
        };
        if rich_lines.is_empty() {
            return;
        }
        let Some(base_metrics) = self.trendline_label_metrics(&rich_lines, lbl) else {
            return;
        };
        let default_color = self.label_color(lbl.fill.as_ref());
        let shaped = self.shape_trendline_lines(&rich_lines, lbl, default_color);
        if shaped.is_empty() {
            return;
        }
        let max_w = shaped
            .iter()
            .map(|line| line.width)
            .max()
            .unwrap_or(Length::ZERO);
        let line_count = i64::try_from(shaped.len()).unwrap_or(1);
        let (inset_x, inset_y) = CHART_DATA_LABEL_INSETS;
        let box_w = max_w + inset_x + inset_x;
        let box_h = Length::from_units(base_metrics.line.units() * line_count) + inset_y + inset_y;
        let rect = place_trendline_label_box(lbl, (box_w, box_h), end_pt, frame);
        if let Some(box_look) = &lbl.box_look {
            self.push_label_box(box_look, rect, frame, items);
        }
        paint_trendline_lines(
            shaped,
            (rect.left + inset_x, rect.top + inset_y + base_metrics.top),
            (max_w, base_metrics.line),
            items,
        );
    }

    fn trendline_label_metrics(
        &mut self,
        rich_lines: &[Vec<TrendlineRichRun>],
        lbl: &TrendlineLabel,
    ) -> Option<super::LabelLines> {
        let first_run = rich_lines.first().and_then(|l| l.first());
        let base_font = first_run
            .and_then(|r| r.font.clone())
            .unwrap_or_else(|| lbl.font.clone());
        let base_size = first_run.and_then(|r| r.size).unwrap_or(lbl.size);
        let base_props = RunProps {
            font_ascii: Some(base_font.clone()),
            font_hansi: Some(base_font),
            size: Some(base_size),
            bold: lbl.bold.then_some(true),
            italic: lbl.italic.then_some(true),
            ..RunProps::default()
        };
        self.lines_of(&base_props)
    }

    fn shape_trendline_lines(
        &mut self,
        lines: &[Vec<TrendlineRichRun>],
        lbl: &TrendlineLabel,
        default_color: Rgb,
    ) -> Vec<ShapedTrendlineLine> {
        lines
            .iter()
            .map(|runs| self.shape_one_trendline_line(runs, lbl, default_color))
            .collect()
    }

    fn shape_one_trendline_line(
        &mut self,
        runs: &[TrendlineRichRun],
        lbl: &TrendlineLabel,
        default_color: Rgb,
    ) -> ShapedTrendlineLine {
        let mut shaped_runs = Vec::new();
        let mut width = Length::ZERO;
        for run in runs {
            let base_sz = run.size.unwrap_or(lbl.size);
            let scale_den = script_scale_den();
            let eff_sz = if run.baseline != 0 {
                (base_sz * SCRIPT_SCALE_NUM + scale_den / 2) / scale_den
            } else {
                base_sz
            };
            let run_font = run.font.clone().unwrap_or_else(|| lbl.font.clone());
            let props = RunProps {
                font_ascii: Some(run_font.clone()),
                font_hansi: Some(run_font),
                size: Some(eff_sz),
                bold: run.bold.unwrap_or(lbl.bold).then_some(true),
                italic: run.italic.unwrap_or(lbl.italic).then_some(true),
                ..RunProps::default()
            };
            let color = run
                .fill
                .as_ref()
                .map_or(default_color, |c| self.label_color(Some(c)));
            if let Some(text) = self.chart_text(&props, &run.text) {
                width += text.width();
                let base_units = base_sz * Length::UNITS_PER_POINT / HALF_POINTS_PER_POINT;
                let y_lift = Length::from_units(base_units * run.baseline / DRAWING_WHOLE);
                shaped_runs.push(ShapedTrendlineRun {
                    text,
                    color,
                    y_lift,
                });
            }
        }
        ShapedTrendlineLine {
            runs: shaped_runs,
            width,
        }
    }
}

fn place_trendline_label_box(
    lbl: &TrendlineLabel,
    (box_w, box_h): (Length, Length),
    end_pt: Point,
    frame: Edges<Length>,
) -> Edges<Length> {
    let gap = CHART_DATA_LABEL_GAP + CHART_DATA_LABEL_GAP;
    let auto_left = end_pt.x - gap - box_w;
    let auto_top = end_pt.y - box_h.div_toward_zero(2);
    let (left, top) = match lbl.manual_layout {
        Some(ml) => {
            let dx = Fixed::from_decimal(ml.x)
                .and_then(|f| scale_fixed_length(frame.width(), f))
                .unwrap_or(Length::ZERO);
            let dy = Fixed::from_decimal(ml.y)
                .and_then(|f| scale_fixed_length(frame.height(), f))
                .unwrap_or(Length::ZERO);
            let x = if ml.x_edge {
                frame.left + dx
            } else {
                auto_left + dx
            };
            let y = if ml.y_edge {
                frame.top + dy
            } else {
                auto_top + dy
            };
            (x, y)
        }
        None => (auto_left, auto_top),
    };
    Edges {
        left,
        top,
        right: left + box_w,
        bottom: top + box_h,
    }
}

fn paint_trendline_lines(
    shaped: Vec<ShapedTrendlineLine>,
    (inner_left, first_baseline): (Length, Length),
    (max_w, line_step): (Length, Length),
    items: &mut Vec<Item>,
) {
    for (line_idx, line) in shaped.into_iter().enumerate() {
        let idx = i64::try_from(line_idx).unwrap_or(0);
        let line_y = first_baseline + Length::from_units(line_step.units() * idx);
        let mut x = inner_left + (max_w - line.width).div_toward_zero(2);
        for run in line.runs {
            let run_y = line_y - run.y_lift;
            let w = run.text.width();
            run.text.push_items(x, run_y, run.color, items);
            x += w;
        }
    }
}

struct ShapedTrendlineRun {
    text: ChartText,
    color: Rgb,
    y_lift: Length,
}

struct ShapedTrendlineLine {
    runs: Vec<ShapedTrendlineRun>,
    width: Length,
}

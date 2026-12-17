//! Layout, OLS regression fitting, automatic axis-range contribution, and painting of chart
//! trendlines (`<c:trendline>`) and trendline equation / R² labels (`<c:trendlineLbl>`).

use std::fmt::Write as _;

use f_office_drawingml::shape::ShapeLook;
use f_office_paint::{Group, GroupClip, Item, Point, Rgb, stroke};
use f_office_units::scale::{HALF_POINTS_PER_POINT, PERCENT, THOUSANDTHS};
use f_office_units::{Edges, Length};

use super::labels::ChartText;
use super::{Across, BarDirection, Layout, ValueAxis, path};
use crate::chart::{
    ChartGroup, Columns, Decimal, Series, Trendline, TrendlineLabel, TrendlineRichRun,
    TrendlineType,
};
use crate::params::{CHART_DATA_LABEL_GAP, CHART_DATA_LABEL_INSETS};
use crate::props::RunProps;

/// Number of evenly spaced curve samples for non-linear trendlines (`poly`, `exp`, `log`, `power`).
const CURVE_SAMPLES: usize = 128;
/// Denominator for DrawingML `baseline` percentage (`100_000` = 100%).
const BASELINE_WHOLE: i64 = PERCENT * THOUSANDTHS;
/// DrawingML subscript/superscript font scale numerator (`2 / 3`).
const SCRIPT_SCALE_NUM: i64 = 2;
/// DrawingML subscript/superscript font scale denominator (`2 / 3`).
const SCRIPT_SCALE_DEN: i64 = 3;
/// Superscript baseline shift (`+30%` in DrawingML thousandths of a percent).
const SUPERSCRIPT_BASELINE: i64 = 30_000;
/// Decimal precision digits when converting fitted `f64` values back to [`Decimal`].
const DECIMAL_SCALE_DIGITS: i32 = 6;
/// Multiplier corresponding to `10^DECIMAL_SCALE_DIGITS`.
const DECIMAL_SCALE_F64: f64 = 1_000_000.0;
/// Precision floor for QR pivot and R² denominator checks.
const NUMERICAL_EPS: f64 = 1e-12;
/// Maximum fractional digits for Excel/Word `General` trendline coefficients.
const AUTO_MAX_DECIMALS: usize = 4;
/// Significant digits for Excel/Word `General` trendline coefficients (`>= 1`).
const AUTO_SIG_DIGITS: usize = 5;

/// Fitted regression model ready to evaluate, sample, and format.
#[derive(Clone, Debug)]
pub(super) struct FittedTrendline {
    kind: TrendlineType,
    /// Polynomial coefficients `[c0, c1, ..., cd]` (linear uses `[b, a]`), or `[b, c]` for
    /// exp/log/power, or empty for `MovingAvg`.
    coeffs: Vec<f64>,
    /// Coefficient of determination `R²` (`None` for `MovingAvg` or degenerate zero-variance data).
    r_squared: Option<f64>,
    /// Plotted `(x, y)` samples in chart data coordinates.
    samples: Vec<(f64, f64)>,
}

impl FittedTrendline {
    fn eval(&self, x: f64) -> Option<f64> {
        let y = match self.kind {
            TrendlineType::Linear | TrendlineType::Poly { .. } => {
                let mut acc = 0.0;
                for &c in self.coeffs.iter().rev() {
                    acc = acc * x + c;
                }
                acc
            }
            TrendlineType::Exp => {
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                c * (b * x).exp()
            }
            TrendlineType::Log => {
                if x <= 0.0 {
                    return None;
                }
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                c * x.ln() + b
            }
            TrendlineType::Power => {
                if x <= 0.0 {
                    return None;
                }
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                c * x.powf(b)
            }
            TrendlineType::MovingAvg { .. } => return None,
        };
        y.is_finite().then_some(y)
    }

    /// Automatic equation and/or R² lines formatted like Excel/Word.
    fn auto_lines(&self, disp_eq: bool, disp_rsqr: bool) -> Vec<Vec<TrendlineRichRun>> {
        let mut lines = Vec::new();
        if disp_eq && let Some(eq_runs) = self.equation_runs() {
            lines.push(eq_runs);
        }
        if disp_rsqr && let Some(r2) = self.r_squared {
            lines.push(vec![plain_run(format!("R\u{00B2} = {}", format_sig(r2)))]);
        }
        lines
    }

    fn equation_runs(&self) -> Option<Vec<TrendlineRichRun>> {
        match self.kind {
            TrendlineType::Linear => {
                let b = *self.coeffs.first()?;
                let a = *self.coeffs.get(1)?;
                let mut text = format!("y = {}x", format_sig(a));
                append_signed_term(&mut text, b, "");
                Some(vec![plain_run(text)])
            }
            TrendlineType::Poly { .. } => Some(poly_equation_runs(&self.coeffs)),
            TrendlineType::Exp => {
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                Some(vec![
                    plain_run(format!("y = {}e", format_sig(c))),
                    sup_run(format!("{}x", format_sig(b))),
                ])
            }
            TrendlineType::Log => {
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                let mut text = format!("y = {}ln(x)", format_sig(c));
                append_signed_term(&mut text, b, "");
                Some(vec![plain_run(text)])
            }
            TrendlineType::Power => {
                let b = *self.coeffs.first()?;
                let c = *self.coeffs.get(1)?;
                Some(vec![
                    plain_run(format!("y = {}x", format_sig(c))),
                    sup_run(format_sig(b)),
                ])
            }
            TrendlineType::MovingAvg { .. } => None,
        }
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
        baseline: SUPERSCRIPT_BASELINE,
        fill: None,
    }
}

fn append_signed_term(out: &mut String, val: f64, suffix: &str) {
    if val.abs() < NUMERICAL_EPS {
        return;
    }
    if val >= 0.0 {
        let _ = write!(out, " + {}{suffix}", format_sig(val));
    } else {
        let _ = write!(out, " - {}{suffix}", format_sig(-val));
    }
}

fn poly_equation_runs(coeffs: &[f64]) -> Vec<TrendlineRichRun> {
    let mut runs: Vec<TrendlineRichRun> = Vec::new();
    let mut first = true;
    for (power, &c) in coeffs.iter().enumerate().rev() {
        if c.abs() < NUMERICAL_EPS && !(first && power == 0) {
            continue;
        }
        let prefix = if first {
            if c < 0.0 { "y = -" } else { "y = " }
        } else if c < 0.0 {
            " - "
        } else {
            " + "
        };
        first = false;
        let mag = format_sig(c.abs());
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

/// Formats `v` matching Excel/Word `General` trendline coefficients (5 significant digits, at
/// most 4 decimal places for `|v| >= 1`, and 4 decimal places for `|v| < 1`: `1.1714`, `11.667`,
/// `0.8333`, `10.5`, `9.6`, `1`).
fn format_sig(v: f64) -> String {
    if !v.is_finite() || v.abs() < NUMERICAL_EPS {
        return "0".to_owned();
    }
    let abs = v.abs();
    let decimals = if abs >= 1.0 {
        let int_digits = usize::try_from(abs.log10().floor() as isize + 1).unwrap_or(1);
        AUTO_SIG_DIGITS
            .saturating_sub(int_digits)
            .min(AUTO_MAX_DECIMALS)
    } else {
        AUTO_MAX_DECIMALS
    };
    let raw = format!("{v:.decimals$}");
    if raw.contains('.') {
        let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        }
    } else {
        raw
    }
}

/// Converts a [`Decimal`] to `f64`.
fn decimal_to_f64(d: Decimal) -> f64 {
    (d.digits as f64) * 10_f64.powi(d.exponent)
}

/// Converts a finite `f64` to [`Decimal`] at `DECIMAL_SCALE_DIGITS` fractional digits.
fn f64_to_decimal(v: f64) -> Option<Decimal> {
    if !v.is_finite() {
        return None;
    }
    let scaled = (v * DECIMAL_SCALE_F64).round();
    if scaled.abs() > (i64::MAX as f64) {
        return None;
    }
    Some(
        Decimal {
            digits: scaled as i64,
            exponent: -DECIMAL_SCALE_DIGITS,
        }
        .normalized(),
    )
}

/// Solves `min ||A x - b||_2` via Householder QR decomposition on an `m x n` row-major matrix
/// (`m >= n`). Returns `None` when the system is rank-deficient.
fn solve_ols_qr(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let m = a.len();
    let n = a.first()?.len();
    if m < n || n == 0 {
        return None;
    }
    for col in 0..n {
        let norm_sq: f64 = (col..m).map(|r| a[r][col] * a[r][col]).sum();
        let norm = norm_sq.sqrt();
        if norm < NUMERICAL_EPS {
            return None;
        }
        let sign = if a[col][col] >= 0.0 { 1.0 } else { -1.0 };
        let u0 = a[col][col] + sign * norm;
        let mut v = vec![0.0; m - col];
        v[0] = 1.0;
        for row in (col + 1)..m {
            v[row - col] = a[row][col] / u0;
        }
        let beta = 2.0 / v.iter().map(|x| x * x).sum::<f64>();
        for c in col..n {
            let dot: f64 = (col..m).map(|r| v[r - col] * a[r][c]).sum();
            for r in col..m {
                a[r][c] -= beta * dot * v[r - col];
            }
        }
        let dot_b: f64 = (col..m).map(|r| v[r - col] * b[r]).sum();
        for r in col..m {
            b[r] -= beta * dot_b * v[r - col];
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let diag = a[row][row];
        if diag.abs() < NUMERICAL_EPS {
            return None;
        }
        let sum: f64 = ((row + 1)..n).map(|c| a[row][c] * x[c]).sum();
        x[row] = (b[row] - sum) / diag;
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

fn fit_polynomial(
    points: &[(f64, f64)],
    degree: usize,
    intercept: Option<f64>,
) -> Option<Vec<f64>> {
    let free_start = usize::from(intercept.is_some());
    let cols = degree + 1 - free_start;
    if points.len() < cols || cols == 0 {
        return None;
    }
    let c0 = intercept.unwrap_or(0.0);
    // Scale x by max(|x|) so the Vandermonde columns stay well-conditioned up to degree 6.
    let scale = points
        .iter()
        .map(|(x, _)| x.abs())
        .fold(0.0_f64, f64::max)
        .max(1.0);
    let a: Vec<Vec<f64>> = points
        .iter()
        .map(|&(x, _)| {
            let u = x / scale;
            (free_start..=degree)
                .map(|p| u.powi(i32::try_from(p).unwrap_or(0)))
                .collect()
        })
        .collect();
    let b: Vec<f64> = points.iter().map(|&(_, y)| y - c0).collect();
    let scaled_coeffs = solve_ols_qr(a, b)?;
    let mut coeffs = Vec::with_capacity(degree + 1);
    if intercept.is_some() {
        coeffs.push(c0);
    }
    for (idx, val) in scaled_coeffs.into_iter().enumerate() {
        let power = idx + free_start;
        coeffs.push(val / scale.powi(i32::try_from(power).unwrap_or(0)));
    }
    Some(coeffs)
}

fn compute_r_squared(points: &[(f64, f64)], eval: impl Fn(f64) -> Option<f64>) -> Option<f64> {
    let n = points.len() as f64;
    if points.len() < 2 {
        return None;
    }
    let mean_y = points.iter().map(|&(_, y)| y).sum::<f64>() / n;
    let ss_tot: f64 = points.iter().map(|&(_, y)| (y - mean_y).powi(2)).sum();
    if ss_tot < NUMERICAL_EPS {
        return None;
    }
    let mut ss_res = 0.0;
    for &(x, y) in points {
        let pred = eval(x)?;
        ss_res += (y - pred).powi(2);
    }
    let r2 = 1.0 - ss_res / ss_tot;
    r2.is_finite().then_some(r2)
}

/// Extracts `(x, y)` data pairs for `series` (using `x_values` for scatter charts and 1-based
/// category indices `1..=n` for category charts).
fn series_points(series: &Series, x_values: Option<&[Decimal]>) -> Vec<(f64, f64)> {
    match x_values {
        Some(xs) => xs
            .iter()
            .zip(&series.values)
            .filter_map(|(&x, &y)| Some((decimal_to_f64(x), decimal_to_f64(y?))))
            .collect(),
        None => series
            .values
            .iter()
            .enumerate()
            .filter_map(|(i, &y)| Some(((i + 1) as f64, decimal_to_f64(y?))))
            .collect(),
    }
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
    let is_category = x_values.is_none();
    let intercept = tl.intercept.map(decimal_to_f64);
    let (x_min, x_max) = pts
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &(x, _)| {
            (lo.min(x), hi.max(x))
        });
    let fwd = decimal_to_f64(tl.forward).max(0.0);
    let bwd = decimal_to_f64(tl.backward).max(0.0);
    let x_start = if is_category {
        (x_min - bwd).max(0.5)
    } else {
        x_min - bwd
    };
    let x_end = x_max + fwd;
    if !x_start.is_finite() || !x_end.is_finite() || x_end <= x_start {
        return None;
    }

    if let TrendlineType::MovingAvg { period } = tl.kind {
        let p = usize::try_from(period).ok()?.max(2);
        if pts.len() < p {
            return None;
        }
        let samples = (p..=pts.len())
            .map(|end| {
                let avg = pts[(end - p)..end].iter().map(|&(_, y)| y).sum::<f64>() / (p as f64);
                (pts[end - 1].0, avg)
            })
            .collect();
        return Some(FittedTrendline {
            kind: tl.kind,
            coeffs: Vec::new(),
            r_squared: None,
            samples,
        });
    }

    let coeffs = fit_model_coeffs(&pts, tl.kind, intercept)?;
    let mut fitted = FittedTrendline {
        kind: tl.kind,
        coeffs,
        r_squared: None,
        samples: Vec::new(),
    };
    fitted.r_squared = compute_r_squared(&pts, |x| fitted.eval(x));
    let count = if tl.kind == TrendlineType::Linear {
        1
    } else {
        CURVE_SAMPLES
    };
    let mut samples = Vec::with_capacity(count + 1);
    for step in 0..=count {
        let t = (step as f64) / (count as f64);
        let x = x_start + t * (x_end - x_start);
        if let Some(y) = fitted.eval(x) {
            samples.push((x, y));
        }
    }
    if samples.len() < 2 {
        return None;
    }
    fitted.samples = samples;
    Some(fitted)
}

fn fit_model_coeffs(
    pts: &[(f64, f64)],
    kind: TrendlineType,
    intercept: Option<f64>,
) -> Option<Vec<f64>> {
    match kind {
        TrendlineType::Linear => fit_polynomial(pts, 1, intercept),
        TrendlineType::Poly { order } => fit_polynomial(pts, usize::from(order), intercept),
        TrendlineType::Exp => {
            let log_pts: Vec<(f64, f64)> = pts
                .iter()
                .filter(|&&(_, y)| y > 0.0)
                .map(|&(x, y)| (x, y.ln()))
                .collect();
            let log_int = intercept.and_then(|c| (c > 0.0).then(|| c.ln()));
            let lin = fit_polynomial(&log_pts, 1, log_int)?;
            Some(vec![lin[1], lin[0].exp()])
        }
        TrendlineType::Log => {
            let log_pts: Vec<(f64, f64)> = pts
                .iter()
                .filter(|&&(x, _)| x > 0.0)
                .map(|&(x, y)| (x.ln(), y))
                .collect();
            let lin = fit_polynomial(&log_pts, 1, None)?;
            Some(vec![lin[0], lin[1]])
        }
        TrendlineType::Power => {
            let log_pts: Vec<(f64, f64)> = pts
                .iter()
                .filter(|&&(x, y)| x > 0.0 && y > 0.0)
                .map(|&(x, y)| (x.ln(), y.ln()))
                .collect();
            let lin = fit_polynomial(&log_pts, 1, None)?;
            Some(vec![lin[1], lin[0].exp()])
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
            let (lo, hi) = fitted
                .samples
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &(_, y)| {
                    (a.min(y), b.max(y))
                });
            if let Some(d) = f64_to_decimal(lo) {
                out.push(d);
            }
            if let Some(d) = f64_to_decimal(hi) {
                out.push(d);
            }
        }
    }
    out
}

/// Maps data `(x, y)` into page coordinates inside `plot`.
fn map_point(
    (x, y): (f64, f64),
    (axis, across, mid_cat, total_cats): (&ValueAxis, Across<'_>, bool, usize),
    (plot, direction): (Edges<Length>, BarDirection),
) -> Option<Point> {
    let y_dec = f64_to_decimal(y)?;
    let val_span = direction.values(plot);
    let val_pos = axis.along_unclamped(val_span, y_dec)?;
    let across_pos = match across {
        Across::Values(x_axis, _) => {
            let x_dec = f64_to_decimal(x)?;
            x_axis.along_unclamped((plot.left, plot.right), x_dec)?
        }
        Across::Bands => {
            let (from, to) = match direction {
                BarDirection::Up => (plot.left, plot.right),
                BarDirection::Right => (plot.bottom, plot.top),
            };
            let span = (to - from).units() as f64;
            let frac = if mid_cat && total_cats > 1 {
                (x - 1.0) / ((total_cats - 1) as f64)
            } else {
                let n = total_cats.max(1) as f64;
                (x - 0.5) / n
            };
            Length::from_units(from.units() + (frac * span).round() as i64)
        }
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
            _ => None,
        };
        let mid_cat = chart.category_cross().both_mid();
        let total_cats = chart.categories;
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
            let ser_axis = if idx >= secondary_start {
                secondary.unwrap_or(axis)
            } else {
                axis
            };
            let xs = scatter_xs.and_then(|all| all.get(idx)).map(Vec::as_slice);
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
                            (ser_axis, across, mid_cat, total_cats),
                            (plot, direction),
                        )
                    })
                    .collect();
                if let Some(look) = &tl.look
                    && let Some(item) = trendline_stroke_item(
                        &pts,
                        look,
                        plot,
                        &self.shaper.theme().shapes,
                        &self.context.quirks,
                    )
                {
                    strokes.push(item);
                }
                if let (Some(lbl), Some(&end_pt)) = (&tl.label, pts.last()) {
                    self.push_trendline_label(&fitted, tl, lbl, (end_pt, frame), &mut labels);
                }
            }
        }
        (strokes, labels)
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
        let default_color = self.label_color(lbl.fill.as_ref());
        let base_props = RunProps {
            font_ascii: Some(lbl.font.clone()),
            font_hansi: Some(lbl.font.clone()),
            size: Some(lbl.size),
            bold: lbl.bold.then_some(true),
            italic: lbl.italic.then_some(true),
            ..RunProps::default()
        };
        let Some(base_metrics) = self.lines_of(&base_props) else {
            return;
        };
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
        let gap = CHART_DATA_LABEL_GAP + CHART_DATA_LABEL_GAP;
        let auto_left = end_pt.x - gap - box_w;
        let auto_top = end_pt.y - box_h.div_toward_zero(2);
        let (left, top) = match lbl.manual_layout {
            Some(ml) => {
                let dx = scale_fraction(frame.width(), ml.x);
                let dy = scale_fraction(frame.height(), ml.y);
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
        let rect = Edges {
            left,
            top,
            right: left + box_w,
            bottom: top + box_h,
        };
        if let Some(box_look) = &lbl.box_look {
            self.push_label_box(box_look, rect, frame, items);
        }
        let first_baseline = top + inset_y + base_metrics.top;
        for (line_idx, line) in shaped.into_iter().enumerate() {
            let line_y =
                first_baseline + Length::from_units(base_metrics.line.units() * (line_idx as i64));
            let mut x = left + inset_x + (max_w - line.width).div_toward_zero(2);
            for run in line.runs {
                let run_y = line_y - run.y_lift;
                let w = run.text.width();
                run.text.push_items(x, run_y, run.color, items);
                x += w;
            }
        }
    }

    fn shape_trendline_lines(
        &mut self,
        lines: &[Vec<TrendlineRichRun>],
        lbl: &TrendlineLabel,
        default_color: Rgb,
    ) -> Vec<ShapedTrendlineLine> {
        lines
            .iter()
            .map(|runs| {
                let mut shaped_runs = Vec::new();
                let mut width = Length::ZERO;
                for run in runs {
                    let base_sz = run.size.unwrap_or(lbl.size);
                    let eff_sz = if run.baseline != 0 {
                        (base_sz * SCRIPT_SCALE_NUM + SCRIPT_SCALE_DEN / 2) / SCRIPT_SCALE_DEN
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
                        let y_lift = Length::from_units(base_units * run.baseline / BASELINE_WHOLE);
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
            })
            .collect()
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

fn scale_fraction(span: Length, frac: Decimal) -> Length {
    let f = decimal_to_f64(frac);
    Length::from_units(((span.units() as f64) * f).round() as i64)
}

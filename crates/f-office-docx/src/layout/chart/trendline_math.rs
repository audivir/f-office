//! Pure-integer 128-bit fixed-point arithmetic (`10^12` scale) and Householder QR ordinary least
//! squares regression for chart trendlines, bit-identical across native and WASM targets.

use f_office_units::scale::{PERCENT, TENTHS, THOUSANDTHS, THOUSANDTHS_DIGITS};

use crate::chart::Decimal;
use crate::fields_eval::mul_div_u128_round_half_away;

/// Fractional decimal digits of [`Fixed`] (`12`).
const FIXED_DIGITS: usize = 2 * 2 * THOUSANDTHS_DIGITS;
/// Fixed-point unit `1.0` (`10^12`).
const SCALE: i128 =
    (THOUSANDTHS as i128) * (THOUSANDTHS as i128) * (THOUSANDTHS as i128) * (THOUSANDTHS as i128);
const SCALE_U: u128 = SCALE.unsigned_abs();
/// Output decimal digits when converting [`Fixed`] back to [`Decimal`] (`6`).
const DECIMAL_OUT_DIGITS: usize = 2 * THOUSANDTHS_DIGITS;
/// Divisor from `10^12` to `10^6` (`10^6`).
const DECIMAL_OUT_DIV: i128 = (THOUSANDTHS as i128) * (THOUSANDTHS as i128);
/// Small non-zero floor (`10^-9` = `1_000` in `10^12` units) for rank/variance checks.
const TINY: u128 = (THOUSANDTHS as i128).unsigned_abs();
/// Maximum fractional digits for Excel/Word `General` trendline coefficients (`4`).
const AUTO_MAX_DECIMALS: usize = 2 + 2;
/// Significant digits for Excel/Word `General` trendline coefficients (`5`).
const AUTO_SIG_DIGITS: usize = 2 + THOUSANDTHS_DIGITS;
/// Number of Taylor/atanh iterations for `ln` and `exp` (`20`, full 12-digit convergence).
const SERIES_STEPS: i64 = 2 * TENTHS;
/// Denominator `3` in `ln(2) = 2 * atanh(1/3)`.
const LN_TWO_DENOM: usize = THOUSANDTHS_DIGITS;

/// Signed fixed-point real number scaled by `10^12` (`±1.7e26` range, 12 fractional digits).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Fixed(i128);

impl Fixed {
    pub(super) const ZERO: Self = Self(0);
    pub(super) const ONE: Self = Self(SCALE);
    pub(super) const HALF: Self = Self(SCALE / 2);

    pub(super) const fn from_i64(n: i64) -> Option<Self> {
        match (n as i128).checked_mul(SCALE) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    pub(super) fn from_usize(n: usize) -> Option<Self> {
        Self::from_i64(i64::try_from(n).ok()?)
    }

    pub(super) fn from_decimal(d: Decimal) -> Option<Self> {
        let digits = i128::from(d.digits);
        if digits == 0 {
            return Some(Self::ZERO);
        }
        let shift = d.exponent.checked_add(i32::try_from(FIXED_DIGITS).ok()?)?;
        let ten = i128::from(TENTHS);
        let raw = if shift >= 0 {
            let pow = ten.checked_pow(u32::try_from(shift).ok()?)?;
            digits.checked_mul(pow)?
        } else {
            let Some(pow) = u32::try_from(-shift).ok().and_then(|e| ten.checked_pow(e)) else {
                return Some(Self::ZERO);
            };
            round_div_i128(digits, pow)?
        };
        Some(Self(raw))
    }

    pub(super) fn to_decimal(self) -> Option<Decimal> {
        let scaled = round_div_i128(self.0, DECIMAL_OUT_DIV)?;
        let digits = i64::try_from(scaled).ok()?;
        let exponent = -i32::try_from(DECIMAL_OUT_DIGITS).ok()?;
        Some(Decimal { digits, exponent }.normalized())
    }

    pub(super) const fn raw(self) -> i128 {
        self.0
    }

    pub(super) const fn abs(self) -> Self {
        Self(self.0.saturating_abs())
    }

    pub(super) const fn neg(self) -> Option<Self> {
        match self.0.checked_neg() {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    pub(super) const fn is_tiny(self) -> bool {
        self.0.unsigned_abs() < TINY
    }

    pub(super) const fn add(self, rhs: Self) -> Option<Self> {
        match self.0.checked_add(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    pub(super) const fn sub(self, rhs: Self) -> Option<Self> {
        match self.0.checked_sub(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    pub(super) fn mul(self, rhs: Self) -> Option<Self> {
        let neg = (self.0 < 0) ^ (rhs.0 < 0);
        let mag =
            mul_div_u128_round_half_away(self.0.unsigned_abs(), rhs.0.unsigned_abs(), SCALE_U)?;
        signed_from_mag(mag, neg)
    }

    pub(super) fn div(self, rhs: Self) -> Option<Self> {
        if rhs.0 == 0 {
            return None;
        }
        let neg = (self.0 < 0) ^ (rhs.0 < 0);
        let mag =
            mul_div_u128_round_half_away(self.0.unsigned_abs(), SCALE_U, rhs.0.unsigned_abs())?;
        signed_from_mag(mag, neg)
    }

    pub(super) fn pow_usize(self, exp: usize) -> Option<Self> {
        let mut acc = Self::ONE;
        for _ in 0..exp {
            acc = acc.mul(self)?;
        }
        Some(acc)
    }

    /// Fixed-point square root via integer `u128::isqrt` (scaling by `10^12`).
    pub(super) fn sqrt(self) -> Option<Self> {
        if self.0 < 0 {
            return None;
        }
        if self.0 == 0 {
            return Some(Self::ZERO);
        }
        let mag = self.0.unsigned_abs();
        let root = if let Some(prod) = mag.checked_mul(SCALE_U) {
            prod.isqrt()
        } else {
            mag.isqrt().checked_mul(DECIMAL_OUT_DIV.unsigned_abs())?
        };
        Some(Self(i128::try_from(root).ok()?))
    }

    /// Natural logarithm `ln(x)` for `x > 0`, using binary range reduction into `[1, 2)` and the
    /// fast-converging `2 * atanh((m - 1) / (m + 1))` series.
    pub(super) fn ln(self) -> Option<Self> {
        if self.0 <= 0 {
            return None;
        }
        let (mantissa, shift_k) = reduce_to_unit_interval(self)?;
        let two = Self::from_i64(2)?;
        let arg = mantissa.sub(Self::ONE)?.div(mantissa.add(Self::ONE)?)?;
        let base = atanh_series(arg)?.mul(two)?;
        let shift = ln_two()?.mul(Self::from_i64(shift_k)?)?;
        base.add(shift)
    }

    /// Exponential `exp(x)` using range reduction `x = k * ln(2) + r` (`|r| <= ln(2)/2`) and a
    /// 20-term Taylor series.
    pub(super) fn exp(self) -> Option<Self> {
        let ln2 = ln_two()?;
        let k_fixed = self.div(ln2)?;
        let shift_k = i64::try_from(round_div_i128(k_fixed.0, SCALE)?).ok()?;
        let rem = self.sub(ln2.mul(Self::from_i64(shift_k)?)?)?;
        scale_pow2(exp_taylor(rem)?, shift_k)
    }

    /// Formats `self` matching Excel/Word `General` trendline coefficients: 5 significant digits
    /// capped at 4 decimal places for `|v| >= 1`, and 4 decimal places for `|v| < 1`.
    pub(super) fn format_sig(self) -> String {
        if self.is_tiny() {
            return "0".to_owned();
        }
        let neg = self.0 < 0;
        let mag = self.0.unsigned_abs();
        let whole = mag / SCALE_U;
        let decimals = if whole >= 1 {
            AUTO_SIG_DIGITS
                .saturating_sub(count_digits(whole))
                .min(AUTO_MAX_DECIMALS)
        } else {
            AUTO_MAX_DECIMALS
        };
        let ten = u128::try_from(TENTHS).unwrap_or(1);
        let drop_pow = ten.pow(u32::try_from(FIXED_DIGITS - decimals).unwrap_or(0));
        let rounded = (mag + drop_pow / 2) / drop_pow;
        if rounded == 0 {
            return "0".to_owned();
        }
        let dec_pow = ten.pow(u32::try_from(decimals).unwrap_or(0));
        let int_part = rounded / dec_pow;
        let frac_part = rounded % dec_pow;
        let sign = if neg { "-" } else { "" };
        if decimals == 0 || frac_part == 0 {
            return format!("{sign}{int_part}");
        }
        let frac_str = format!("{frac_part:0decimals$}");
        let trimmed = frac_str.trim_end_matches('0');
        format!("{sign}{int_part}.{trimmed}")
    }
}

fn round_div_i128(num: i128, denom: i128) -> Option<i128> {
    let half = denom / 2;
    if num >= 0 {
        Some(num.checked_add(half)? / denom)
    } else {
        Some(num.checked_sub(half)? / denom)
    }
}

fn reduce_to_unit_interval(mut mantissa: Fixed) -> Option<(Fixed, i64)> {
    let two = Fixed::from_i64(2)?;
    let mut shift_k: i64 = 0;
    while mantissa >= two {
        mantissa = Fixed(mantissa.0 / 2);
        shift_k += 1;
    }
    while mantissa < Fixed::ONE {
        mantissa = Fixed(mantissa.0.checked_mul(2)?);
        shift_k -= 1;
    }
    Some((mantissa, shift_k))
}

fn exp_taylor(rem: Fixed) -> Option<Fixed> {
    let mut term = Fixed::ONE;
    let mut sum = Fixed::ONE;
    for step in 1..=SERIES_STEPS {
        term = term.mul(rem)?.div(Fixed::from_i64(step)?)?;
        sum = sum.add(term)?;
        if term.0 == 0 {
            break;
        }
    }
    Some(sum)
}

fn signed_from_mag(mag: u128, neg: bool) -> Option<Fixed> {
    let signed = i128::try_from(mag).ok()?;
    Some(Fixed(if neg { signed.checked_neg()? } else { signed }))
}

fn count_digits(mut n: u128) -> usize {
    let ten = u128::try_from(TENTHS).unwrap_or(1);
    let mut digits = 1;
    while n >= ten {
        n /= ten;
        digits += 1;
    }
    digits
}

fn atanh_series(arg: Fixed) -> Option<Fixed> {
    let arg_sq = arg.mul(arg)?;
    let mut pow = arg;
    let mut sum = Fixed::ZERO;
    for step in 0..SERIES_STEPS {
        let denom = Fixed::from_i64(2 * step + 1)?;
        let term = pow.div(denom)?;
        sum = sum.add(term)?;
        if term.0 == 0 {
            break;
        }
        pow = pow.mul(arg_sq)?;
    }
    Some(sum)
}

fn ln_two() -> Option<Fixed> {
    let third = Fixed::ONE.div(Fixed::from_usize(LN_TWO_DENOM)?)?;
    atanh_series(third)?.mul(Fixed::from_i64(2)?)
}

fn scale_pow2(mut val: Fixed, shift_k: i64) -> Option<Fixed> {
    if !(-PERCENT..=PERCENT).contains(&shift_k) {
        return None;
    }
    if shift_k >= 0 {
        for _ in 0..shift_k {
            val = Fixed(val.0.checked_mul(2)?);
        }
    } else {
        for _ in 0..(-shift_k) {
            val = Fixed(val.0 / 2);
        }
    }
    Some(val)
}

/// Solves `min ||A x - b||_2` via Householder QR decomposition in 128-bit fixed-point arithmetic.
pub(super) fn solve_ols_qr(mut matrix: Vec<Vec<Fixed>>, mut rhs: Vec<Fixed>) -> Option<Vec<Fixed>> {
    let rows = matrix.len();
    let cols = matrix.first()?.len();
    if rows < cols || cols == 0 {
        return None;
    }
    for col in 0..cols {
        apply_householder_col(&mut matrix, &mut rhs, col, (rows, cols))?;
    }
    back_substitute(&matrix, &rhs, cols)
}

fn column_norm(matrix: &[Vec<Fixed>], col: usize, rows: usize) -> Option<Fixed> {
    let mut norm_sq = Fixed::ZERO;
    for row in matrix.get(col..rows)? {
        let val = *row.get(col)?;
        norm_sq = norm_sq.add(val.mul(val)?)?;
    }
    norm_sq.sqrt()
}

fn sum_squares(values: &[Fixed]) -> Option<Fixed> {
    let mut total = Fixed::ZERO;
    for &entry in values {
        total = total.add(entry.mul(entry)?)?;
    }
    Some(total)
}

fn householder_pivot(diag: Fixed, norm: Fixed) -> Option<Fixed> {
    if diag >= Fixed::ZERO {
        diag.add(norm)
    } else {
        diag.sub(norm)
    }
}

fn householder_vector(
    matrix: &[Vec<Fixed>],
    col: usize,
    rows: usize,
) -> Option<(Vec<Fixed>, Fixed)> {
    let norm = column_norm(matrix, col, rows)?;
    if norm.is_tiny() {
        return None;
    }
    let diag = *matrix.get(col)?.get(col)?;
    let pivot = householder_pivot(diag, norm)?;
    let mut reflector = Vec::with_capacity(rows - col);
    reflector.push(Fixed::ONE);
    for row in matrix.get((col + 1)..rows)? {
        reflector.push(row.get(col)?.div(pivot)?);
    }
    let beta = Fixed::from_i64(2)?.div(sum_squares(&reflector)?)?;
    Some((reflector, beta))
}

fn reflect_matrix_col(
    matrix: &mut [Vec<Fixed>],
    (reflector, beta): (&[Fixed], Fixed),
    (col, target_col): (usize, usize),
) -> Option<()> {
    let mut dot = Fixed::ZERO;
    for (offset, &vi) in reflector.iter().enumerate() {
        let val = *matrix.get(col + offset)?.get(target_col)?;
        dot = dot.add(vi.mul(val)?)?;
    }
    let factor = beta.mul(dot)?;
    for (offset, &vi) in reflector.iter().enumerate() {
        let cell = matrix.get_mut(col + offset)?.get_mut(target_col)?;
        *cell = cell.sub(factor.mul(vi)?)?;
    }
    Some(())
}

fn reflect_rhs(rhs: &mut [Fixed], reflector: &[Fixed], beta: Fixed, col: usize) -> Option<()> {
    let mut dot_rhs = Fixed::ZERO;
    for (offset, &vi) in reflector.iter().enumerate() {
        dot_rhs = dot_rhs.add(vi.mul(*rhs.get(col + offset)?)?)?;
    }
    let factor_rhs = beta.mul(dot_rhs)?;
    for (offset, &vi) in reflector.iter().enumerate() {
        let cell = rhs.get_mut(col + offset)?;
        *cell = cell.sub(factor_rhs.mul(vi)?)?;
    }
    Some(())
}

fn apply_householder_col(
    matrix: &mut [Vec<Fixed>],
    rhs: &mut [Fixed],
    col: usize,
    (rows, cols): (usize, usize),
) -> Option<()> {
    let (reflector, beta) = householder_vector(matrix, col, rows)?;
    for target_col in col..cols {
        reflect_matrix_col(matrix, (&reflector, beta), (col, target_col))?;
    }
    reflect_rhs(rhs, &reflector, beta, col)
}

fn row_upper_dot(row: &[Fixed], sol: &[Fixed], start: usize, cols: usize) -> Option<Fixed> {
    let mut sum = Fixed::ZERO;
    for col in start..cols {
        sum = sum.add(row.get(col)?.mul(*sol.get(col)?)?)?;
    }
    Some(sum)
}

fn back_substitute(matrix: &[Vec<Fixed>], rhs: &[Fixed], cols: usize) -> Option<Vec<Fixed>> {
    let mut sol = vec![Fixed::ZERO; cols];
    for row in (0..cols).rev() {
        let row_slice = matrix.get(row)?;
        let diag = *row_slice.get(row)?;
        if diag.is_tiny() {
            return None;
        }
        let sum = row_upper_dot(row_slice, &sol, row + 1, cols)?;
        *sol.get_mut(row)? = rhs.get(row)?.sub(sum)?.div(diag)?;
    }
    Some(sol)
}

/// Fits a polynomial of `degree` (with optional fixed y-intercept) in scaled coordinates `u = x / scale`.
pub(super) fn fit_polynomial(
    points: &[(Fixed, Fixed)],
    degree: usize,
    intercept: Option<Fixed>,
) -> Option<Vec<Fixed>> {
    let free_start = usize::from(intercept.is_some());
    let cols = degree + 1 - free_start;
    if points.len() < cols || cols == 0 {
        return None;
    }
    let c0 = intercept.unwrap_or(Fixed::ZERO);
    let scale = points
        .iter()
        .map(|&(x, _)| x.abs())
        .max()
        .unwrap_or(Fixed::ONE)
        .max(Fixed::ONE);
    let (matrix, rhs) = build_vandermonde(points, (free_start, degree), (c0, scale))?;
    let scaled_coeffs = solve_ols_qr(matrix, rhs)?;
    let mut coeffs = Vec::with_capacity(degree + 1);
    if intercept.is_some() {
        coeffs.push(c0);
    }
    for (idx, val) in scaled_coeffs.into_iter().enumerate() {
        coeffs.push(val.div(scale.pow_usize(idx + free_start)?)?);
    }
    Some(coeffs)
}

fn build_vandermonde(
    points: &[(Fixed, Fixed)],
    (free_start, degree): (usize, usize),
    (c0, scale): (Fixed, Fixed),
) -> Option<(Vec<Vec<Fixed>>, Vec<Fixed>)> {
    let cols = degree + 1 - free_start;
    let mut matrix = Vec::with_capacity(points.len());
    let mut rhs = Vec::with_capacity(points.len());
    for &(x, y) in points {
        let scaled_x = x.div(scale)?;
        let mut row = Vec::with_capacity(cols);
        for power in free_start..=degree {
            row.push(scaled_x.pow_usize(power)?);
        }
        matrix.push(row);
        rhs.push(y.sub(c0)?);
    }
    Some((matrix, rhs))
}

/// Computes `R² = 1 - SS_res / SS_tot` in fixed-point arithmetic.
pub(super) fn compute_r_squared(
    points: &[(Fixed, Fixed)],
    eval: impl Fn(Fixed) -> Option<Fixed>,
) -> Option<Fixed> {
    if points.len() < 2 {
        return None;
    }
    let mean_y = mean_of_y(points)?;
    let mut ss_tot = Fixed::ZERO;
    let mut ss_res = Fixed::ZERO;
    for &(x, y) in points {
        let dy = y.sub(mean_y)?;
        ss_tot = ss_tot.add(dy.mul(dy)?)?;
        let err = y.sub(eval(x)?)?;
        ss_res = ss_res.add(err.mul(err)?)?;
    }
    if ss_tot.is_tiny() {
        return None;
    }
    Fixed::ONE.sub(ss_res.div(ss_tot)?)
}

fn mean_of_y(points: &[(Fixed, Fixed)]) -> Option<Fixed> {
    let mut sum_y = Fixed::ZERO;
    for &(_, y) in points {
        sum_y = sum_y.add(y)?;
    }
    sum_y.div(Fixed::from_usize(points.len())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: &str, y: &str) -> (Fixed, Fixed) {
        (
            Fixed::from_decimal(Decimal::parse(x).unwrap()).unwrap(),
            Fixed::from_decimal(Decimal::parse(y).unwrap()).unwrap(),
        )
    }

    fn format_coeffs(coeffs: &[Fixed]) -> Vec<String> {
        coeffs.iter().map(|c| c.format_sig()).collect()
    }

    #[test]
    fn fits_linear_polynomial_and_fixed_intercept_regressions_and_formats_sig_figs() {
        let linear_pts = [
            pt("1", "10"),
            pt("2", "15"),
            pt("3", "18"),
            pt("4", "24"),
            pt("5", "28"),
            pt("6", "34"),
        ];
        let coeffs = fit_polynomial(&linear_pts, 1, None).unwrap();
        let fixed_int = fit_polynomial(&linear_pts, 1, Some(Fixed::from_i64(2).unwrap())).unwrap();
        let poly_pts = [
            pt("1", "12"),
            pt("2", "20"),
            pt("3", "5"),
            pt("4", "3"),
            pt("5", "25"),
        ];
        let poly = fit_polynomial(&poly_pts, 4, None).unwrap();
        let r2 = compute_r_squared(&poly_pts, |x| {
            let mut acc = Fixed::ZERO;
            for &c in poly.iter().rev() {
                acc = acc.mul(x)?.add(c)?;
            }
            Some(acc)
        })
        .unwrap();
        assert_eq!(
            (
                format_coeffs(&coeffs),
                format_coeffs(&fixed_int),
                format_coeffs(&poly),
                r2.format_sig(),
            ),
            (
                vec!["5".to_owned(), "4.7143".to_owned()],
                vec!["2".to_owned(), "5.4066".to_owned()],
                vec![
                    "-80".to_owned(),
                    "160.58".to_owned(),
                    "-83.958".to_owned(),
                    "16.417".to_owned(),
                    "-1.0417".to_owned(),
                ],
                "1".to_owned(),
            )
        );
    }

    #[test]
    fn evaluates_fixed_sqrt_ln_and_exp_without_floating_point() {
        let two = Fixed::from_i64(2).unwrap();
        assert_eq!(two.sqrt().unwrap().format_sig(), "1.4142");
        let ln_two = two.ln().unwrap();
        assert_eq!(ln_two.format_sig(), "0.6931");
        assert_eq!(ln_two.exp().unwrap().format_sig(), "2");
        let e = Fixed::ONE.exp().unwrap();
        assert_eq!(e.format_sig(), "2.7183");
        assert_eq!(e.ln().unwrap().format_sig(), "1");
        assert_eq!(Fixed::ZERO.ln(), None);
        assert_eq!(Fixed::from_i64(-1).unwrap().sqrt(), None);
    }
}

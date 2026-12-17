//! Exact fixed-point decimal arithmetic for Word `=` field formulas.
//!
//! Uses an `i128` scaled by `10^9` (`THOUSANDTHS^3`) with widening 256-bit multiply-divide
//! rounding half away from zero. This guarantees exact base-10 rounding (e.g. `ROUND(2.5, 0) = 3`,
//! `0.1 + 0.2 = 0.3`) and bit-for-bit determinism across platforms with zero floating-point ops.

use f_office_units::scale::{PERCENT, TENTHS, THOUSANDTHS};

use crate::configuration::NumberSeparators;
use crate::params::{
    FORMULA_DECIMAL_PLACES, FORMULA_LN2_SCALED, FORMULA_SERIES_TERMS, MAX_FORMULA_EXPONENT,
};

/// Scale factor `10^9` (`1_000_000_000`), matching [`FORMULA_DECIMAL_PLACES`].
pub(crate) const SCALE: i128 =
    (THOUSANDTHS as i128) * (THOUSANDTHS as i128) * (THOUSANDTHS as i128);

/// One hundred as `i128`.
const HUNDRED: i128 = PERCENT as i128;

/// A signed fixed-point decimal with 9 fractional digits (`raw / 10^9`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct FormulaDecimal {
    raw: i128,
}

/// Arithmetic failure during formula evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArithmeticError {
    /// Division or modulo by zero, or zero raised to a negative power.
    ZeroDivide,
    /// Value exceeded the representable fixed-point range or exponent cap.
    Overflow,
    /// Domain error such as a negative base raised to a non-integer exponent.
    Domain,
}

/// A parsed numeric literal together with the number of fractional digits written in the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ParsedLiteral {
    /// Parsed decimal value.
    pub(crate) value: FormulaDecimal,
    /// Count of fractional digits written after the decimal separator in the literal.
    pub(crate) fractional_digits: u32,
}

impl FormulaDecimal {
    /// Zero (`0`).
    pub const ZERO: Self = Self { raw: 0 };

    /// One (`1`).
    pub const ONE: Self = Self { raw: SCALE };

    /// Constructs a decimal from an exact integer.
    #[must_use]
    pub const fn from_i64(value: i64) -> Self {
        Self {
            raw: (value as i128) * SCALE,
        }
    }

    /// Constructs a decimal from a raw `10^9`-scaled integer.
    #[must_use]
    pub(crate) const fn from_raw(raw: i128) -> Self {
        Self { raw }
    }

    /// Returns `true` when the value is zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.raw == 0
    }

    /// Returns `true` when the value is strictly negative.
    #[must_use]
    pub const fn is_negative(self) -> bool {
        self.raw < 0
    }

    /// Returns `-1`, `0`, or `1` matching Word's `SIGN(x)`.
    #[must_use]
    pub const fn signum(self) -> Self {
        if self.raw > 0 {
            Self::ONE
        } else if self.raw < 0 {
            Self { raw: -SCALE }
        } else {
            Self::ZERO
        }
    }

    /// Negates the value, checking for overflow.
    pub(crate) fn checked_neg(self) -> Result<Self, ArithmeticError> {
        self.raw
            .checked_neg()
            .map(Self::from_raw)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Absolute value, checking for overflow.
    pub(crate) fn checked_abs(self) -> Result<Self, ArithmeticError> {
        self.raw
            .checked_abs()
            .map(Self::from_raw)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Truncates toward zero (matching Word `INT(-2.3) = -2`, `INT(2.9) = 2`).
    #[must_use]
    pub const fn trunc(self) -> Self {
        Self {
            raw: (self.raw / SCALE) * SCALE,
        }
    }

    /// Truncated integer part as `i128`.
    #[must_use]
    pub const fn trunc_i128(self) -> i128 {
        self.raw / SCALE
    }

    /// Checked addition.
    pub(crate) fn checked_add(self, rhs: Self) -> Result<Self, ArithmeticError> {
        self.raw
            .checked_add(rhs.raw)
            .map(Self::from_raw)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Checked subtraction.
    pub(crate) fn checked_sub(self, rhs: Self) -> Result<Self, ArithmeticError> {
        self.raw
            .checked_sub(rhs.raw)
            .map(Self::from_raw)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Checked multiplication rounded half away from zero.
    pub(crate) fn checked_mul(self, rhs: Self) -> Result<Self, ArithmeticError> {
        let neg = (self.raw < 0) ^ (rhs.raw < 0);
        let mag = mul_div_u128_round_half_away(
            self.raw.unsigned_abs(),
            rhs.raw.unsigned_abs(),
            SCALE.unsigned_abs(),
        )
        .ok_or(ArithmeticError::Overflow)?;
        signed_from_mag(mag, neg).map(Self::from_raw)
    }

    /// Checked division rounded half away from zero.
    pub(crate) fn checked_div(self, rhs: Self) -> Result<Self, ArithmeticError> {
        if rhs.raw == 0 {
            return Err(ArithmeticError::ZeroDivide);
        }
        let neg = (self.raw < 0) ^ (rhs.raw < 0);
        let mag = mul_div_u128_round_half_away(
            self.raw.unsigned_abs(),
            SCALE.unsigned_abs(),
            rhs.raw.unsigned_abs(),
        )
        .ok_or(ArithmeticError::Overflow)?;
        signed_from_mag(mag, neg).map(Self::from_raw)
    }

    /// Divides by `100` (postfix `%` operator).
    pub(crate) fn div_percent(self) -> Result<Self, ArithmeticError> {
        self.checked_div(Self {
            raw: HUNDRED * SCALE,
        })
    }

    /// Remainder with the sign of the dividend (matching Word `MOD(-10, 3) = -1`).
    pub(crate) fn checked_rem(self, rhs: Self) -> Result<Self, ArithmeticError> {
        if rhs.raw == 0 {
            return Err(ArithmeticError::ZeroDivide);
        }
        self.raw
            .checked_rem(rhs.raw)
            .map(Self::from_raw)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Rounds half away from zero to `places` decimal places (negative `places` rounds tens,
    /// hundreds, etc., matching Word `ROUND(1234.56, -2) = 1200`).
    pub(crate) fn round_places(self, places: i32) -> Result<Self, ArithmeticError> {
        let neg = self.raw < 0;
        let mag = self.raw.unsigned_abs();
        let max_places = i32::try_from(FORMULA_DECIMAL_PLACES).unwrap_or(i32::MAX);
        if places >= max_places {
            return Ok(self);
        }
        let drop_digits = u32::try_from(max_places.saturating_sub(places)).unwrap_or(u32::MAX);
        let Some(step) = pow10_u128(drop_digits) else {
            return Ok(Self::ZERO);
        };
        let q = mag / step;
        let r = mag % step;
        let rounded_q = if r >= step - r {
            q.checked_add(1).ok_or(ArithmeticError::Overflow)?
        } else {
            q
        };
        let rounded_mag = rounded_q
            .checked_mul(step)
            .ok_or(ArithmeticError::Overflow)?;
        signed_from_mag(rounded_mag, neg).map(Self::from_raw)
    }

    /// Raises `self` to `exp`.
    pub(crate) fn checked_pow(self, exp: Self) -> Result<Self, ArithmeticError> {
        if exp.raw % SCALE == 0 {
            let n = exp.raw / SCALE;
            return pow_integer(self, n);
        }
        if self.raw < 0 {
            return Err(ArithmeticError::Domain);
        }
        if self.raw == 0 {
            return if exp.raw > 0 {
                Ok(Self::ZERO)
            } else {
                Err(ArithmeticError::ZeroDivide)
            };
        }
        let ln_base = ln_scaled(self)?;
        let product = exp.checked_mul(ln_base)?;
        exp_scaled(product)
    }

    /// Parses a plain formula numeric literal (digits with optional decimal separator).
    pub(crate) fn parse_literal(text: &str, decimal_sep: char) -> Option<ParsedLiteral> {
        let (neg, rest) = strip_leading_sign(text);
        let parts = scan_literal_digits(rest, decimal_sep)?;
        let pad = FORMULA_DECIMAL_PLACES.saturating_sub(parts.frac_digits);
        let scaled_frac = parts.frac_part.checked_mul(pow10_u128(pad)?)?;
        let mut mag = parts
            .int_part
            .checked_mul(SCALE.unsigned_abs())?
            .checked_add(scaled_frac)?;
        let half_radix = u32::try_from(TENTHS / 2).ok()?;
        if parts.round_up_digit.is_some_and(|d| d >= half_radix) {
            mag = mag.checked_add(1)?;
        }
        let raw = signed_from_mag(mag, neg).ok()?;
        Some(ParsedLiteral {
            value: Self::from_raw(raw),
            fractional_digits: parts.frac_digits,
        })
    }

    /// Parses a table cell's visible text as a numeric value, accepting optional whitespace,
    /// currency symbols (`$`, `€`, `£`, `¥`), grouping separators, trailing `%`, and accounting
    /// parentheses such as `(200.50)` or `($200.50)`.
    #[must_use]
    pub fn parse_cell_value(text: &str, separators: NumberSeparators) -> Option<Self> {
        let affixes = strip_cell_affixes(text)?;
        let normalized = normalize_cell_digits(affixes.core, separators)?;
        let parsed = Self::parse_literal(&normalized, separators.decimal())?;
        let mut value = parsed.value;
        if affixes.is_percent {
            value = value.div_percent().ok()?;
        }
        if affixes.is_negative {
            value = value.checked_neg().ok()?;
        }
        Some(value)
    }

    /// Splits the value into `(is_negative, whole_part, frac_part)` after rounding half away
    /// from zero to `places` decimal digits (`0..=FORMULA_DECIMAL_PLACES`).
    pub(crate) fn split_rounded(self, places: u32) -> Result<(bool, u128, u128), ArithmeticError> {
        let clamped = places.min(FORMULA_DECIMAL_PLACES);
        let rounded = self.round_places(i32::try_from(clamped).unwrap_or(i32::MAX))?;
        let neg = rounded.raw < 0;
        let mag = rounded.raw.unsigned_abs();
        let scale = SCALE.unsigned_abs();
        let whole = mag / scale;
        let frac_full = mag % scale;
        let drop = FORMULA_DECIMAL_PLACES.saturating_sub(clamped);
        let divisor = pow10_u128(drop).unwrap_or(1);
        let frac = frac_full / divisor;
        Ok((neg, whole, frac))
    }
}

struct LiteralParts {
    int_part: u128,
    frac_part: u128,
    frac_digits: u32,
    round_up_digit: Option<u32>,
}

fn strip_leading_sign(text: &str) -> (bool, &str) {
    if let Some(rest) = text.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = text.strip_prefix('+') {
        (false, rest)
    } else {
        (false, text)
    }
}

impl LiteralParts {
    fn push_digit(&mut self, digit: u32, seen_dot: bool, radix: u128) -> Option<()> {
        if seen_dot {
            self.frac_digits = self.frac_digits.saturating_add(1);
            if self.frac_digits <= FORMULA_DECIMAL_PLACES {
                self.frac_part = self
                    .frac_part
                    .checked_mul(radix)?
                    .checked_add(u128::from(digit))?;
            } else if self.round_up_digit.is_none() {
                self.round_up_digit = Some(digit);
            }
        } else {
            self.int_part = self
                .int_part
                .checked_mul(radix)?
                .checked_add(u128::from(digit))?;
        }
        Some(())
    }
}

fn scan_literal_digits(text: &str, decimal_sep: char) -> Option<LiteralParts> {
    let radix_u32 = u32::try_from(TENTHS).ok()?;
    let radix_u128 = u128::from(radix_u32);
    let mut parts = LiteralParts {
        int_part: 0,
        frac_part: 0,
        frac_digits: 0,
        round_up_digit: None,
    };
    let mut seen_dot = false;
    let mut seen_digit = false;

    for ch in text.chars() {
        if ch == decimal_sep && !seen_dot {
            seen_dot = true;
            continue;
        }
        let digit = ch.to_digit(radix_u32)?;
        seen_digit = true;
        parts.push_digit(digit, seen_dot, radix_u128)?;
    }
    seen_digit.then_some(parts)
}

struct CellAffixes<'a> {
    core: &'a str,
    is_negative: bool,
    is_percent: bool,
}

fn strip_cell_affixes(text: &str) -> Option<CellAffixes<'_>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (inner, paren_neg) = match trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        Some(rest) => (rest.trim(), true),
        None => (trimmed, false),
    };
    let (mut core, sign_neg) = strip_leading_prefixes(inner);
    core = core.trim_end();
    let is_percent = core.ends_with('%');
    if let Some(rest) = core.strip_suffix('%') {
        core = rest.trim_end();
    }
    if let Some(rest) = strip_currency_suffix(core) {
        core = rest.trim_end();
    }
    (!core.is_empty()).then_some(CellAffixes {
        core,
        is_negative: paren_neg ^ sign_neg,
        is_percent,
    })
}

fn strip_leading_prefixes(mut text: &str) -> (&str, bool) {
    let mut sign_neg = false;
    let mut seen_sign = false;
    loop {
        let before = text.len();
        text = text.trim_start();
        if !seen_sign && let Some(rest) = text.strip_prefix('-') {
            sign_neg = true;
            seen_sign = true;
            text = rest;
        } else if !seen_sign && let Some(rest) = text.strip_prefix('+') {
            seen_sign = true;
            text = rest;
        } else if let Some(rest) = strip_currency_prefix(text) {
            text = rest;
        }
        if text.len() == before {
            return (text, sign_neg);
        }
    }
}

fn normalize_cell_digits(core: &str, separators: NumberSeparators) -> Option<String> {
    let mut normalized = String::with_capacity(core.len());
    let dec = separators.decimal();
    let grp = separators.group();
    let mut seen_dec = false;
    for ch in core.chars() {
        if ch == grp && !seen_dec {
            continue;
        }
        if ch == dec && !seen_dec {
            seen_dec = true;
            normalized.push(dec);
        } else if ch.is_ascii_digit() {
            normalized.push(ch);
        } else {
            return None;
        }
    }
    Some(normalized)
}

fn strip_currency_prefix(s: &str) -> Option<&str> {
    const SYMBOLS: [char; 4] = ['$', '\u{20AC}', '\u{00A3}', '\u{00A5}'];
    let first = s.chars().next()?;
    if SYMBOLS.contains(&first) {
        s.get(first.len_utf8()..)
    } else {
        None
    }
}

fn strip_currency_suffix(s: &str) -> Option<&str> {
    const SYMBOLS: [char; 4] = ['$', '\u{20AC}', '\u{00A3}', '\u{00A5}'];
    let last = s.chars().next_back()?;
    if SYMBOLS.contains(&last) {
        s.get(..s.len().checked_sub(last.len_utf8())?)
    } else {
        None
    }
}

/// Computes `10^exp` as `u128`, returning `None` on overflow.
pub(crate) fn pow10_u128(exp: u32) -> Option<u128> {
    u128::try_from(TENTHS).ok()?.checked_pow(exp)
}

fn signed_from_mag(mag: u128, neg: bool) -> Result<i128, ArithmeticError> {
    if neg {
        let min_mag = i128::MIN.unsigned_abs();
        if mag == min_mag {
            Ok(i128::MIN)
        } else {
            let pos = i128::try_from(mag).map_err(|_| ArithmeticError::Overflow)?;
            pos.checked_neg().ok_or(ArithmeticError::Overflow)
        }
    } else {
        i128::try_from(mag).map_err(|_| ArithmeticError::Overflow)
    }
}

/// Computes `round_half_away(lhs * rhs / denom)` using exact 256-bit widening integer arithmetic.
pub(crate) fn mul_div_u128_round_half_away(lhs: u128, rhs: u128, denom: u128) -> Option<u128> {
    if denom == 0 {
        return None;
    }
    let (hi, lo) = wide_mul_u128(lhs, rhs);
    if hi >= denom {
        return None;
    }
    let (quot, rem) = wide_div_u128(hi, lo, denom);
    if rem >= denom - rem {
        quot.checked_add(1)
    } else {
        Some(quot)
    }
}

/// Exact `128x128 -> 256`-bit unsigned product `(hi, lo)`.
fn wide_mul_u128(a: u128, b: u128) -> (u128, u128) {
    let shift = u64::BITS;
    let mask = u128::from(u64::MAX);
    let a_lo = a & mask;
    let a_hi = a >> shift;
    let b_lo = b & mask;
    let b_hi = b >> shift;

    let p0 = a_lo * b_lo;
    let p1 = a_lo * b_hi;
    let p2 = a_hi * b_lo;
    let p3 = a_hi * b_hi;

    let mid1 = (p0 >> shift) + (p1 & mask) + (p2 & mask);
    let lo = (p0 & mask) | (mid1 << shift);
    let hi = p3 + (p1 >> shift) + (p2 >> shift) + (mid1 >> shift);
    (hi, lo)
}

/// Exact `256 / 128 -> (quotient, remainder)` when `hi < d`.
fn wide_div_u128(mut hi: u128, mut lo: u128, d: u128) -> (u128, u128) {
    let mut q: u128 = 0;
    let top_bit = u128::BITS - 1;
    for _ in 0..u128::BITS {
        let carry_hi = hi >> top_bit;
        hi = (hi << 1) | (lo >> top_bit);
        lo <<= 1;
        q <<= 1;
        if carry_hi != 0 || hi >= d {
            hi = hi.wrapping_sub(d);
            q |= 1;
        }
    }
    (q, hi)
}

fn pow_integer(base: FormulaDecimal, n: i128) -> Result<FormulaDecimal, ArithmeticError> {
    let limit = i128::from(MAX_FORMULA_EXPONENT);
    if n > limit || n < -limit {
        return Err(ArithmeticError::Overflow);
    }
    if n == 0 {
        return Ok(FormulaDecimal::ONE);
    }
    let negative = n < 0;
    if negative && base.is_zero() {
        return Err(ArithmeticError::ZeroDivide);
    }
    let mut exp = n.unsigned_abs();
    let mut acc = FormulaDecimal::ONE;
    let mut factor = base;
    while exp > 0 {
        if exp & 1 == 1 {
            acc = acc.checked_mul(factor)?;
        }
        exp >>= 1;
        if exp > 0 {
            factor = factor.checked_mul(factor)?;
        }
    }
    if negative {
        FormulaDecimal::ONE.checked_div(acc)
    } else {
        Ok(acc)
    }
}

/// Deterministic fixed-point natural logarithm for `x > 0`.
fn ln_scaled(x: FormulaDecimal) -> Result<FormulaDecimal, ArithmeticError> {
    if x.raw <= 0 {
        return Err(ArithmeticError::Domain);
    }
    let two_scale = SCALE * 2;
    let mut y = x.raw;
    let mut k: i128 = 0;
    while y >= two_scale {
        y = (y + 1) / 2;
        k += 1;
    }
    while y < SCALE {
        y = y.checked_mul(2).ok_or(ArithmeticError::Overflow)?;
        k -= 1;
    }
    let y_dec = FormulaDecimal::from_raw(y);
    let num = y_dec.checked_sub(FormulaDecimal::ONE)?;
    let den = y_dec.checked_add(FormulaDecimal::ONE)?;
    let z = num.checked_div(den)?;
    let z2 = z.checked_mul(z)?;

    let mut term = z;
    let mut sum = FormulaDecimal::ZERO;
    for step in 0..FORMULA_SERIES_TERMS {
        let denom = i128::try_from(step * 2 + 1).map_err(|_| ArithmeticError::Overflow)?;
        let contrib = FormulaDecimal::from_raw(term.raw / denom);
        if contrib.is_zero() {
            break;
        }
        sum = sum.checked_add(contrib)?;
        term = term.checked_mul(z2)?;
    }
    let ln_y = sum.checked_add(sum)?;
    let ln_shift = k
        .checked_mul(FORMULA_LN2_SCALED)
        .ok_or(ArithmeticError::Overflow)?;
    ln_y.checked_add(FormulaDecimal::from_raw(ln_shift))
}

/// Deterministic fixed-point exponential `e^x`.
fn exp_scaled(x: FormulaDecimal) -> Result<FormulaDecimal, ArithmeticError> {
    let k = x.raw / FORMULA_LN2_SCALED;
    let r = FormulaDecimal::from_raw(x.raw - k * FORMULA_LN2_SCALED);

    let mut sum = FormulaDecimal::ONE;
    let mut term = FormulaDecimal::ONE;
    for step in 1..=FORMULA_SERIES_TERMS {
        let divisor = i128::try_from(step).map_err(|_| ArithmeticError::Overflow)?;
        term = term.checked_mul(r)?;
        term = FormulaDecimal::from_raw(term.raw / divisor);
        if term.is_zero() {
            break;
        }
        sum = sum.checked_add(term)?;
    }
    let mut result = sum.raw;
    if k >= 0 {
        for _ in 0..k {
            result = result.checked_mul(2).ok_or(ArithmeticError::Overflow)?;
        }
    } else {
        let neg_k = k.unsigned_abs();
        for _ in 0..neg_k {
            result /= 2;
            if result == 0 {
                break;
            }
        }
    }
    Ok(FormulaDecimal::from_raw(result))
}

//! The sine and the cosine of an angle in [`DEGREE`]s, from their power series
//! on an eighth of a turn, with additions and multiplications alone, so that they are the same
//! on every machine.

use crate::DEGREE;

/// A quarter turn in [`DEGREE`]s.
const QUARTER: i64 = 90 * DEGREE;

/// Half a turn in radians, the nearest `f64`.
const HALF_TURN_RADIANS: f64 = std::f64::consts::PI;

/// The terms of each series after the first.
const TERMS: u32 = 10;

/// The sine and the cosine of `angle` [`DEGREE`]s.
pub(crate) fn sin_cos(angle: i64) -> (f64, f64) {
    let quarter = angle.div_euclid(QUARTER);
    let rest = angle.rem_euclid(QUARTER);
    let (sin, cos) = small(rest);
    match quarter.rem_euclid(4) {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

/// The sine of `frac * π` for `frac` in `0.0..=1.0`, from the same power series as [`sin_cos`].
pub(crate) fn sin_half_turn(frac: f64) -> f64 {
    let clamped = frac.clamp(0.0, 1.0);
    let reduced = clamped.min(1.0 - clamped);
    small_radians(reduced * HALF_TURN_RADIANS).0
}

/// The cosine of `frac * π` for `frac` in `0.0..=1.0`, from the same power series as [`sin_cos`].
pub(crate) fn cos_half_turn(frac: f64) -> f64 {
    let clamped = frac.clamp(0.0, 1.0);
    if clamped <= 0.5 {
        small_radians(clamped * HALF_TURN_RADIANS).1
    } else {
        -small_radians((1.0 - clamped) * HALF_TURN_RADIANS).1
    }
}

/// The sine and the cosine of `angle` [`DEGREE`]s, from 0 to a quarter turn.
fn small(angle: i64) -> (f64, f64) {
    small_radians(radians(angle))
}

/// The sine and the cosine of `x` radians in `0..=π/2`, by a fixed [`TERMS`]-term power series.
fn small_radians(x: f64) -> (f64, f64) {
    let square = x * x;
    let (mut sin, mut cos) = (x, 1.0);
    let (mut sin_term, mut cos_term) = (x, 1.0);
    for n in 1..=TERMS {
        let step = f64::from(2 * n);
        sin_term = -sin_term * square / (step * (step + 1.0));
        cos_term = -cos_term * square / ((step - 1.0) * step);
        sin += sin_term;
        cos += cos_term;
    }
    (sin, cos)
}

/// `angle` [`DEGREE`]s in radians.
#[expect(
    clippy::cast_precision_loss,
    reason = "an angle of a quarter turn or less is far below 2^52"
)]
fn radians(angle: i64) -> f64 {
    angle as f64 * HALF_TURN_RADIANS / (2.0 * QUARTER as f64)
}

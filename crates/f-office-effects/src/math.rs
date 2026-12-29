//! Deterministic floating-point helpers built exclusively from IEEE 754 additions, subtractions,
//! multiplications, divisions, and square roots so every platform and WebAssembly runtime draws
//! the exact same pixels.

use crate::params::EXP_UNDERFLOW;

/// Number of power-series terms after the constant term in [`exp_negative`].
const EXP_TERMS: u32 = 20;

/// Number of odd-power terms in the `atanh` logarithm series of [`ln_unit`].
const LN_TERMS: u32 = 12;

/// Cutoff `sqrt(0.5)` for scaling `x` in `(0, 1]` into `[sqrt(0.5), sqrt(2))`.
const SQRT_HALF: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Euclidean length `(x^2 + y^2).sqrt()` using IEEE 754 correctly rounded operations alone.
pub(crate) fn norm2(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

/// Raises `base` to the integer power `exp` by repeated squaring.
pub(crate) fn pow_u32(mut base: f64, mut exp: u32) -> f64 {
    let mut result = 1.0;
    while exp > 0 {
        if exp & 1 == 1 {
            result *= base;
        }
        exp >>= 1;
        if exp > 0 {
            base *= base;
        }
    }
    result
}

/// `e^(-t)` for `t >= 0`: halves `t` until `u <= 0.5`, evaluates the alternating Taylor series,
/// and squares back as many times as `t` was halved.
pub(crate) fn exp_negative(t: f64) -> f64 {
    let mut u = t;
    let mut halvings = 0u32;
    while u > 0.5 {
        u /= 2.0;
        halvings += 1;
    }
    let (mut term, mut sum) = (1.0, 1.0);
    for n in 1..=EXP_TERMS {
        term *= -u / f64::from(n);
        sum += term;
    }
    for _ in 0..halvings {
        sum *= sum;
    }
    sum
}

/// Natural logarithm of `x` for `0 < x <= 1`.
fn ln_unit(x: f64) -> f64 {
    let mut m = x;
    let mut doublings = 0u32;
    while m < SQRT_HALF && doublings < 1075 {
        m *= 2.0;
        doublings += 1;
    }
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let mut power = t;
    let mut sum = 0.0;
    for n in 0..LN_TERMS {
        sum += power / f64::from(2 * n + 1);
        power *= t2;
    }
    2.0 * sum - f64::from(doublings) * std::f64::consts::LN_2
}

/// Raises `x` in `[0, 1]` to a non-negative real exponent `exp` using [`ln_unit`] and
/// [`exp_negative`].
pub(crate) fn pow_unit(x: f64, exp: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 || exp <= 0.0 {
        return 1.0;
    }
    let neg_exponent = -exp * ln_unit(x);
    if neg_exponent >= EXP_UNDERFLOW {
        return 0.0;
    }
    exp_negative(neg_exponent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm2_matches_platform_hypot_within_ulp_bound() {
        for xi in -20..=20 {
            for yi in -20..=20 {
                let x = f64::from(xi) * 3.25;
                let y = f64::from(yi) * 2.75;
                let got = norm2(x, y);
                let exact = x.hypot(y);
                assert!((got - exact).abs() <= 1e-14 + exact * 1e-14, "({x}, {y})");
            }
        }
    }

    #[test]
    fn pow_u32_matches_platform_powi() {
        for step in 0..=100 {
            let x = f64::from(step) / 100.0;
            for exp in [0u32, 1, 2, 3, 5, 8, 13] {
                let got = pow_u32(x, exp);
                let exact = x.powi(i32::try_from(exp).unwrap_or(0));
                assert!((got - exact).abs() <= 1e-15 + exact * 1e-14, "{x}^{exp}");
            }
        }
    }

    #[test]
    fn exp_negative_matches_platform_exp() {
        for step in 0..=400 {
            let t = f64::from(step) / 40.0;
            let exact = (-t).exp();
            assert!(
                (exp_negative(t) - exact).abs() <= 1e-15 + exact * 1e-13,
                "{t}"
            );
        }
    }

    #[test]
    fn pow_unit_matches_platform_powf_across_grid() {
        for step in 0..=200 {
            let x = f64::from(step) / 200.0;
            for exp in [0.5, 2.2, 8.0, 8.1, 12.5] {
                let got = pow_unit(x, exp);
                let exact = x.powf(exp);
                assert!(
                    (got - exact).abs() <= 1e-15 + exact * 1e-12,
                    "{x}^{exp}: got {got}, exact {exact}"
                );
            }
        }
        assert_eq!(pow_unit(0.0, 8.1), 0.0);
        assert_eq!(pow_unit(1.0, 8.1), 1.0);
        assert_eq!(pow_unit(1e-100, 8.1), 0.0);
    }
}

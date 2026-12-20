//! Purpose:
//! Sizes a GMP result before libgmp computes it and charges that size against
//! `memory_limit`.
//!
//! Called from:
//! - `crate::ops` before `pow`, `fact`, `binomial`, shifts, bit sets, and imports.
//!
//! Key details:
//! - libgmp aborts the process when an allocation fails, and its result size is set by
//!   an attacker-chosen exponent, count, or shift. php routes GMP's allocator through
//!   `emalloc`, so an oversized result ends in "Allowed memory size ... exhausted"; the
//!   charge here reproduces that fatal (or returns a refusal at a library boundary)
//!   before libgmp is entered.
//! - Estimates are upper bounds on the result's bit length. The charge covers the limbs
//!   plus the decimal text the bridge returns, which is what php's heap would hold.

use elephc_memory_contract::Charge;

/// Decimal digits per bit: `log10(2)`.
const DECIMAL_PER_BIT: f64 = 0.301_029_995_663_981_2;

/// Upper bound on the bit length of `base^exponent` for a base of `base_bits` bits.
/// A power of two (`base_is_pow2`) is exact at `(bits - 1) * exponent + 1`; bases of
/// magnitude one (and zero) never grow, so the caller skips them.
pub(crate) fn pow_bits(base_bits: usize, base_is_pow2: bool, exponent: u64) -> f64 {
    let per = if base_is_pow2 { base_bits.saturating_sub(1) } else { base_bits };
    per as f64 * exponent as f64 + 1.0
}

/// Upper bound on the bit length of `n!`: `n * (log2(n) - 1.44) + log2(n)`, rounded up.
pub(crate) fn factorial_bits(n: u64) -> f64 {
    if n < 2 {
        return 1.0;
    }
    let n = n as f64;
    (n * (n.log2() - 1.442) + n.log2() + 1.0).max(1.0)
}

/// Upper bound on the bit length of `C(n, k)`: it never exceeds `2^n`, nor
/// `(n + k)^min(k, n - k)` for a positive `n`; a negative `n` uses `k` terms of `|n| + k`.
pub(crate) fn binomial_bits(n_abs: f64, n_negative: bool, k: u64) -> f64 {
    let k = k as f64;
    if n_negative {
        return k * (n_abs + k).max(2.0).log2() + 1.0;
    }
    let reduced = k.min((n_abs - k).max(0.0));
    let by_terms = reduced * n_abs.max(2.0).log2() + 1.0;
    by_terms.min(n_abs + 1.0)
}

/// Charges the limbs and decimal text of a result of `bits` bits. Returns `None` when
/// the host refuses (a process-wide fatal in ordinary programs, so this only returns
/// at a library boundary) or the estimate is not representable.
pub(crate) fn charge_result_bits(bits: f64) -> Option<Charge> {
    let bytes = bits / 8.0 + bits * DECIMAL_PER_BIT + 64.0;
    let bytes = if bytes.is_finite() && bytes < usize::MAX as f64 {
        bytes as usize
    } else {
        usize::MAX
    };
    Charge::new(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Powers of two are sized exactly, other bases by their bit length.
    #[test]
    fn pow_estimates_follow_the_base() {
        assert_eq!(pow_bits(2, true, 1_000), 1_001.0);
        assert_eq!(pow_bits(3, false, 10), 31.0);
    }

    /// The factorial estimate is an upper bound for small known values.
    #[test]
    fn factorial_estimate_bounds_known_values() {
        // 20! = 2432902008176640000 needs 62 bits; 100! needs 525 bits.
        assert!(factorial_bits(20) >= 62.0);
        assert!(factorial_bits(100) >= 525.0);
        assert_eq!(factorial_bits(0), 1.0);
    }

    /// The binomial estimate is capped by `n` bits and bounds a central coefficient.
    #[test]
    fn binomial_estimate_is_capped_by_n() {
        assert!(binomial_bits(100_000_000.0, false, 50_000_000) <= 100_000_001.0);
        // C(10, 5) = 252 needs 8 bits.
        assert!(binomial_bits(10.0, false, 5) >= 8.0);
    }

    /// An oversized result is refused by the charge and nothing stays charged.
    #[test]
    fn oversized_result_is_refused() {
        elephc_memory_contract::fake::reset();
        elephc_memory_contract::fake::set_limit(1 << 20);
        assert!(charge_result_bits(pow_bits(2, true, 4_294_967_296)).is_none());
        assert!(charge_result_bits(f64::INFINITY).is_none());
        assert_eq!(elephc_memory_contract::fake::live(), 0);
        assert!(charge_result_bits(pow_bits(2, true, 64)).is_some());
        elephc_memory_contract::fake::reset();
    }
}

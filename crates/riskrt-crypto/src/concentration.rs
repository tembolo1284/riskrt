//! Exact concentration and exposure-limit utilization.
//!
//! Ratios are expressed in basis points:
//!
//! - 100 bps = 1%
//! - 5,000 bps = 50%
//! - 10,000 bps = 100%
//!
//! Ratios are rounded upward.
//! Utilization may exceed 10,000 bps when a limit is breached.

use crate::Reject;

pub const BASIS_POINTS: u128 = 10_000;

/// Diagnostic measurement of one monetary exposure limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitUtilization {
    pub used_cents: u128,

    pub limit_cents: u128,

    /// Remaining capacity under this individual limit.
    ///
    /// This is not executable order capacity.
    pub headroom_cents: u128,

    /// Amount by which the exposure exceeds the limit.
    pub excess_cents: u128,

    /// Ratio of used exposure to the configured limit,
    /// rounded upward in basis points.
    pub utilization_bps: u128,
}

impl LimitUtilization {
    /// Equality with the configured limit is permitted.
    pub const fn is_breached(&self) -> bool {
        self.used_cents > self.limit_cents
    }

    pub const fn is_at_limit(&self) -> bool {
        self.used_cents == self.limit_cents
    }
}

/// Calculate an upward-rounded basis-point ratio.
///
/// Splitting the integer and fractional components avoids
/// multiplying the entire numerator by 10,000.
///
/// Remaining intermediate arithmetic is checked and fails
/// closed if it cannot be represented.
fn ratio_bps(numerator: u128, denominator: u128) -> Result<u128, Reject> {
    if denominator == 0 {
        return Err(Reject::InvalidPolicy);
    }

    let whole = numerator / denominator;

    let remainder = numerator % denominator;

    let whole_bps = whole
        .checked_mul(BASIS_POINTS)
        .ok_or(Reject::ArithmeticOverflow)?;

    let fractional_bps = remainder
        .checked_mul(BASIS_POINTS)
        .ok_or(Reject::ArithmeticOverflow)?
        .div_ceil(denominator);

    whole_bps
        .checked_add(fractional_bps)
        .ok_or(Reject::ArithmeticOverflow)
}

/// Measure current exposure against a configured cap.
///
/// Existing breaches are represented explicitly.
/// They are not rejected by this diagnostic function.
pub fn limit_utilization(used_cents: u128, limit_cents: u128) -> Result<LimitUtilization, Reject> {
    if limit_cents == 0 {
        return Err(Reject::InvalidPolicy);
    }

    let utilization_bps = ratio_bps(used_cents, limit_cents)?;

    Ok(LimitUtilization {
        used_cents,

        limit_cents,

        headroom_cents: limit_cents.saturating_sub(used_cents),

        excess_cents: used_cents.saturating_sub(limit_cents),

        utilization_bps,
    })
}

/// Calculate one asset's share of aggregate marked exposure.
///
/// A completely flat portfolio has zero concentration
/// for every configured asset.
///
/// Independently rounded concentrations may sum to slightly
/// more than 10,000 basis points.
pub fn concentration_bps(
    asset_marked_cents: u128,
    gross_marked_cents: u128,
) -> Result<u128, Reject> {
    if asset_marked_cents > gross_marked_cents {
        return Err(Reject::InvalidSnapshot);
    }

    if gross_marked_cents == 0 {
        return Ok(0);
    }

    ratio_bps(asset_marked_cents, gross_marked_cents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates_limit_utilization() {
        let result = limit_utilization(90_000, 100_000).unwrap();

        assert_eq!(result.utilization_bps, 9_000);

        assert_eq!(result.headroom_cents, 10_000);

        assert_eq!(result.excess_cents, 0);

        assert!(!result.is_breached());
    }

    #[test]
    fn reports_exact_limit_without_breach() {
        let result = limit_utilization(100, 100).unwrap();

        assert_eq!(result.utilization_bps, 10_000);

        assert_eq!(result.headroom_cents, 0);

        assert_eq!(result.excess_cents, 0);

        assert!(result.is_at_limit());

        assert!(!result.is_breached());
    }

    #[test]
    fn reports_limit_breach() {
        let result = limit_utilization(125, 100).unwrap();

        assert_eq!(result.utilization_bps, 12_500);

        assert_eq!(result.headroom_cents, 0);

        assert_eq!(result.excess_cents, 25);

        assert!(result.is_breached());
    }

    #[test]
    fn concentration_rounds_up() {
        assert_eq!(concentration_bps(1, 3), Ok(3_334));

        assert_eq!(concentration_bps(2, 3), Ok(6_667));

        assert_eq!(concentration_bps(3, 3), Ok(10_000));
    }

    #[test]
    fn flat_portfolio_has_zero_concentration() {
        assert_eq!(concentration_bps(0, 0), Ok(0));

        assert_eq!(concentration_bps(0, 100), Ok(0));
    }

    #[test]
    fn rejects_invalid_ratios() {
        assert_eq!(limit_utilization(1, 0), Err(Reject::InvalidPolicy));

        assert_eq!(concentration_bps(101, 100), Err(Reject::InvalidSnapshot));

        assert_eq!(concentration_bps(1, 0), Err(Reject::InvalidSnapshot));
    }

    #[test]
    fn handles_large_exact_ratios() {
        let result = limit_utilization(u128::MAX, u128::MAX).unwrap();

        assert_eq!(result.utilization_bps, 10_000);

        assert!(result.is_at_limit());
    }

    #[test]
    fn rejects_unrepresentable_utilization() {
        assert_eq!(
            limit_utilization(u128::MAX, 1),
            Err(Reject::ArithmeticOverflow)
        );
    }
}

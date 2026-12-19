use crate::{Reject, Units};

/// Checked multiplication that fails closed on overflow.
fn mul(a: u128, b: u128) -> Result<u128, Reject> {
    a.checked_mul(b).ok_or(Reject::ArithmeticOverflow)
}

/// Integer division rounded upward.
///
/// The caller must provide a nonzero denominator.
fn ceil_div(n: u128, d: u128) -> u128 {
    n.div_ceil(d)
}

/// Calculate USD notional, rounded UP to cents.
///
/// Formula:
///
/// ```text
/// lots * quantity_atoms * ticks * price_atoms * 100
/// -------------------------------------------------
///         10^(quantity_scale + price_scale)
/// ```
///
/// Inputs are validated before use.
///
/// Overflow rejects the order even if a rearranged calculation
/// might fit within the integer representation.
pub(crate) fn notional(lots: u64, ticks: u64, units: Units) -> Result<u128, Reject> {
    let factors = [lots, units.quantity_atoms, ticks, units.price_atoms];

    let numerator = factors
        .into_iter()
        .try_fold(100_u128, |total, factor| mul(total, u128::from(factor)))?;

    let denominator = 10_u128.pow(units.quantity_scale + units.price_scale);

    Ok(ceil_div(numerator, denominator))
}

/// Calculate a conservatively buffered USD requirement.
///
/// For example:
///
/// $9.00 notional + 100 bps fee buffer = $9.09.
///
/// Both the input and result are expressed in USD cents.
pub(crate) fn buffered(cents: u128, fee_bps: u32) -> Result<u128, Reject> {
    let multiplier = 10_000 + u128::from(fee_bps);

    Ok(ceil_div(mul(cents, multiplier)?, 10_000))
}

/// Determine whether the proposed limit price is within
/// the permitted deviation from the reference mark.
///
/// Uses integer cross multiplication to avoid division,
/// floating-point arithmetic and intermediate rounding.
pub(crate) fn inside_collar(limit: u64, mark: u64, bps: u32) -> bool {
    u128::from(limit.abs_diff(mark)) * 10_000 <= u128::from(mark) * u128::from(bps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_notional_and_fractional_cent_round_up() {
        let units = Units {
            quantity_atoms: 1,
            quantity_scale: 8,
            price_atoms: 1,
            price_scale: 2,
        };

        assert_eq!(notional(10_000, 9_000_000, units), Ok(900));

        assert_eq!(notional(1, 9_000_000, units), Ok(1));

        assert_eq!(notional(0, 9_000_000, units), Ok(0));
    }

    #[test]
    fn fee_buffer_rounds_up_without_underestimating() {
        assert_eq!(buffered(900, 100), Ok(909));

        assert_eq!(buffered(1, 1), Ok(2));

        assert_eq!(buffered(1, 0), Ok(1));

        assert_eq!(buffered(u128::MAX, 100), Err(Reject::ArithmeticOverflow));
    }

    #[test]
    fn non_unit_increments_and_high_scales() {
        let units = Units {
            quantity_atoms: 5,
            quantity_scale: 3,
            price_atoms: 25,
            price_scale: 2,
        };

        // 3 lots * 0.005 base per lot
        // * 400 ticks * $0.25 per tick
        // = $1.50.

        assert_eq!(notional(3, 400, units), Ok(150));

        let tiny = Units {
            quantity_atoms: 1,
            quantity_scale: 18,
            price_atoms: 1,
            price_scale: 18,
        };

        assert_eq!(notional(1, 1, tiny), Ok(1));
    }

    #[test]
    fn ceiling_division_handles_integer_boundaries() {
        assert_eq!(ceil_div(0, 1), 0);

        assert_eq!(ceil_div(1, 1), 1);

        assert_eq!(ceil_div(10, 3), 4);

        assert_eq!(ceil_div(u128::MAX, 1), u128::MAX);

        assert_eq!(ceil_div(u128::MAX, 2), u128::MAX / 2 + 1);
    }
}

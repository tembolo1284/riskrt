//! Exact accounting amount conversions.
//!
//! USD accounting uses 18 decimal places.
//! Risk-facing USD amounts are converted separately.
//!
//! Fill amounts must be exactly representable. Reservation
//! amounts may be rounded upward to maintain coverage.

use crate::Units;

use super::LedgerError;

pub const USD_SCALE: u32 = 18;

pub const USD_ATOMS_PER_DOLLAR: u128 = 1_000_000_000_000_000_000;

pub const USD_ATOMS_PER_CENT: u128 = 10_000_000_000_000_000;

pub(super) fn base_atoms(lots: u64, units: Units) -> Result<u128, LedgerError> {
    if !units.valid() {
        return Err(LedgerError::InvalidConfiguration);
    }

    u128::from(lots)
        .checked_mul(u128::from(units.quantity_atoms))
        .ok_or(LedgerError::ArithmeticOverflow)
}

/// Return a rational quantity of USD accounting atoms.
fn quote_fraction(lots: u64, ticks: u64, units: Units) -> Result<(u128, u128), LedgerError> {
    if !units.valid() || ticks == 0 {
        return Err(LedgerError::InvalidConfiguration);
    }

    let numerator = base_atoms(lots, units)?
        .checked_mul(u128::from(ticks))
        .and_then(|value| value.checked_mul(u128::from(units.price_atoms)))
        .ok_or(LedgerError::ArithmeticOverflow)?;

    let scale = units.quantity_scale + units.price_scale;

    if scale <= USD_SCALE {
        let multiplier = 10_u128.pow(USD_SCALE - scale);

        let scaled = numerator
            .checked_mul(multiplier)
            .ok_or(LedgerError::ArithmeticOverflow)?;

        Ok((scaled, 1))
    } else {
        let denominator = 10_u128.pow(scale - USD_SCALE);

        Ok((numerator, denominator))
    }
}

/// Calculate the exact quote amount of a fill.
///
/// No accounting rounding is performed.
pub fn exact_quote_atoms(lots: u64, ticks: u64, units: Units) -> Result<u128, LedgerError> {
    let (numerator, denominator) = quote_fraction(lots, ticks, units)?;

    if !numerator.is_multiple_of(denominator) {
        return Err(LedgerError::NonRepresentableAmount);
    }

    Ok(numerator / denominator)
}

/// Calculate a conservatively rounded quote reservation.
pub(super) fn quote_atoms_ceil(lots: u64, ticks: u64, units: Units) -> Result<u128, LedgerError> {
    let (numerator, denominator) = quote_fraction(lots, ticks, units)?;

    Ok(numerator.div_ceil(denominator))
}

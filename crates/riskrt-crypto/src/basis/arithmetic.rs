use crate::{Units, basis::BASE_SCALE};

use super::{
    BasisError as Error,
    BasisResult,
};

pub(super) fn normalize(
    atoms: i128,
    scale: u32,
) -> BasisResult<i128> {
    let shift = BASE_SCALE
        .checked_sub(scale)
        .ok_or(Error::Overflow)?;

    atoms
        .checked_mul(10_i128.pow(shift))
        .ok_or(Error::Overflow)
}

pub(super) fn total_base(
    lots: u64,
    units: Units,
) -> BasisResult<i128> {
    let atoms = i128::from(lots)
        .checked_mul(i128::from(units.quantity_atoms))
        .ok_or(Error::Overflow)?;

    normalize(atoms, units.quantity_scale)
}

pub(super) fn mul(
    a: u128,
    b: u128,
) -> BasisResult<u128> {
    a.checked_mul(b).ok_or(Error::Overflow)
}

pub(super) fn add(
    a: u128,
    b: u128,
) -> BasisResult<u128> {
    a.checked_add(b).ok_or(Error::Overflow)
}

pub(super) fn signed_add(
    a: i128,
    b: i128,
) -> BasisResult<i128> {
    a.checked_add(b).ok_or(Error::Overflow)
}

fn signed(
    magnitude: u128,
    negative: bool,
) -> BasisResult<i128> {
    let value = i128::try_from(magnitude)
        .map_err(|_| Error::Overflow)?;

    Ok(if negative {
        -value
    } else {
        value
    })
}

fn marked_numerator(
    atoms: i128,
    ticks: u64,
    units: Units,
) -> BasisResult<u128> {
    mul(
        mul(
            atoms.unsigned_abs(),
            u128::from(ticks),
        )?,
        u128::from(units.price_atoms),
    )
}

/// Signed delta dollars in cents,
/// rounded away from zero.
pub(super) fn delta_cents(
    atoms: i128,
    ticks: u64,
    units: Units,
) -> BasisResult<i128> {
    let denominator =
        10_u128.pow(BASE_SCALE + units.price_scale);

    let numerator = mul(
        marked_numerator(atoms, ticks, units)?,
        100,
    )?;

    signed(
        numerator.div_ceil(denominator),
        atoms < 0,
    )
}

/// Conservative P&L:
/// gains round down, losses round away from zero.
///
/// cents = base_atoms * price_ticks
///         * price_atoms * shock_bps
///         / 10^(BASE_SCALE + price_scale + 2).
pub(super) fn shocked_pnl(
    atoms: i128,
    ticks: u64,
    units: Units,
    shock_bps: i32,
) -> BasisResult<i128> {
    if atoms == 0 || shock_bps == 0 {
        return Ok(0);
    }

    let negative =
        (atoms < 0) != (shock_bps < 0);

    let denominator = 10_u128.pow(
        BASE_SCALE + units.price_scale + 2,
    );

    let numerator = mul(
        marked_numerator(atoms, ticks, units)?,

        u128::from(shock_bps.unsigned_abs()),
    )?;

    let magnitude = if negative {
        numerator.div_ceil(denominator)
    } else {
        numerator / denominator
    };

    signed(magnitude, negative)
}

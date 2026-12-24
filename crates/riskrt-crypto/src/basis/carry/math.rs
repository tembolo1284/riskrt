use super::{CarryError as Error, CarryResult};

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }

    a
}

/// Cancel common factors before checked multiplication.
///
/// Fail closed if the remaining numerator or
/// denominator cannot fit.
pub(super) fn ratio<const N: usize, const D: usize>(
    mut numerator: [u128; N],
    mut denominator: [u128; D],
    round_up: bool,
) -> CarryResult<u128> {
    if denominator.contains(&0) {
        return Err(Error::Overflow);
    }

    if numerator.contains(&0) {
        return Ok(0);
    }

    for d in &mut denominator {
        for n in &mut numerator {
            let factor = gcd(*n, *d);

            *n /= factor;
            *d /= factor;
        }
    }

    let product = |value: u128, factor: u128| value.checked_mul(factor).ok_or(Error::Overflow);

    let n = numerator.into_iter().try_fold(1_u128, product)?;

    let d = denominator.into_iter().try_fold(1_u128, product)?;

    Ok(if round_up { n.div_ceil(d) } else { n / d })
}

pub(super) fn add(a: u128, b: u128) -> CarryResult<u128> {
    a.checked_add(b).ok_or(Error::Overflow)
}

pub(super) fn difference(credit: u128, debit: u128) -> CarryResult<i128> {
    let magnitude = i128::try_from(credit.abs_diff(debit)).map_err(|_| Error::Overflow)?;

    Ok(if credit < debit {
        -magnitude
    } else {
        magnitude
    })
}

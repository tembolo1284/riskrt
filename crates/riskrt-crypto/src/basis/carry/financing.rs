use crate::AssetState;

use crate::basis::{AssetBasisRisk, BASE_SCALE};

use crate::validation::evidence_expiry;

use super::math::ratio;

use super::{CarryError as Error, CarryResult, FinancingRate, PPM, YEAR_SECONDS};

pub(super) fn validate_rate(rate: FinancingRate, now: u64, max_age: u64) -> CarryResult<u64> {
    if rate.observed_at == 0 || rate.annual_ppm > 1_000_000 {
        return Err(Error::InvalidFinancing);
    }

    Ok(evidence_expiry(rate.observed_at, now, max_age)?)
}

pub(super) fn financing_at(
    exposure: &AssetBasisRisk,
    state: &AssetState,
    rate: FinancingRate,
    duration: u64,
) -> CarryResult<u128> {
    // ACT/365 fixed, simple interest on exact
    // marked spot inventory.
    //
    // Round financing obligations upward.

    ratio(
        [
            exposure.spot_base_atoms.unsigned_abs(),
            u128::from(state.mark_ticks),
            u128::from(state.units.price_atoms),
            100,
            u128::from(rate.annual_ppm),
            u128::from(duration),
        ],
        [
            10_u128.pow(BASE_SCALE),
            10_u128.pow(state.units.price_scale),
            PPM,
            u128::from(YEAR_SECONDS),
        ],
        true,
    )
}

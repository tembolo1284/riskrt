use crate::{LinearExposure, LinearMark};

use crate::validation::evidence_expiry;

use super::math::{add, ratio};

use super::{
    CarryError as Error, CarryResult, FundingEstimate, FundingSchedule, MAX_FUNDING_EVENTS, PPM,
};

pub(super) fn validate_schedule(
    schedule: &FundingSchedule,
    start: u64,
    end: u64,
    max_age: u64,
) -> CarryResult<u64> {
    let gap = schedule
        .first_at
        .checked_sub(start)
        .ok_or(Error::InvalidFunding)?;

    if schedule.observed_at == 0
        || schedule.interval_seconds == 0
        || gap == 0
        || gap > schedule.interval_seconds
        || schedule.rates_ppm.len() > MAX_FUNDING_EVENTS
        || schedule
            .rates_ppm
            .iter()
            .any(|rate| rate.unsigned_abs() > 1_000_000)
    {
        return Err(Error::InvalidFunding);
    }

    // Every event within the holding horizon
    // must be explicitly forecast.

    let count = if schedule.first_at > end {
        0
    } else {
        (end - schedule.first_at) / schedule.interval_seconds + 1
    };

    if count != schedule.rates_ppm.len() as u64 {
        return Err(Error::InvalidFunding);
    }

    Ok(evidence_expiry(schedule.observed_at, start, max_age)?)
}

/// shock_factor = 10_000 + shock in basis points.
///
/// Forecast funding is computed at the given
/// shocked mark, with a constant position and
/// the specified rate per scheduled event.
///
/// Debits round up; credits round down.
pub(super) fn funding_at(
    exposure: &LinearExposure,
    mark: &LinearMark,
    schedule: &FundingSchedule,
    shock_factor: u128,
) -> CarryResult<FundingEstimate> {
    let mut result = FundingEstimate {
        events: schedule.rates_ppm.len(),

        ..FundingEstimate::default()
    };

    for &rate in &schedule.rates_ppm {
        // Positive rate: longs pay.
        // Negative rate: shorts pay.

        let debit = (exposure.signed_base_atoms < 0) == (rate < 0);

        let amount = ratio(
            [
                exposure.signed_base_atoms.unsigned_abs(),
                u128::from(mark.mark_ticks),
                u128::from(mark.units.price_atoms),
                100,
                u128::from(rate.unsigned_abs()),
                shock_factor,
            ],
            [
                10_u128.pow(exposure.base_scale),
                10_u128.pow(mark.units.price_scale),
                PPM,
                10_000,
            ],
            debit,
        )?;

        if debit {
            result.debit_cents = add(result.debit_cents, amount)?;
        } else {
            result.credit_cents = add(result.credit_cents, amount)?;
        }
    }

    Ok(result)
}

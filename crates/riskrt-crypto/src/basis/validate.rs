use crate::validation::evidence_expiry;

use super::{
    BasisError as Error,
    BasisResult,
    BasisSnapshot,
    BasisUniverse,
};

pub(super) fn validate(
    universe: &BasisUniverse,
    snapshot: &BasisSnapshot,
    now: u64,
) -> BasisResult<u64> {
    if universe.version == 0
        || universe.portfolio_id.trim().is_empty()
        || universe.max_age_seconds == 0
        || universe.spot.is_empty()
        || universe
            .spot
            .values()
            .any(|units| !units.valid())
    {
        return Err(Error::InvalidUniverse);
    }

    for (id, spec) in &universe.linear {
        if id != &spec.instrument_id
            || !universe.spot.contains_key(&spec.asset)
        {
            return Err(Error::InvalidUniverse);
        }

        spec.validate()?;
    }

    if snapshot.portfolio_id != universe.portfolio_id {
        return Err(Error::WrongPortfolio);
    }

    if !snapshot.complete_and_idle {
        return Err(Error::Incomplete);
    }

    if now == 0
        || snapshot.version == 0
        || snapshot.observed_at == 0
        || snapshot.spot.keys().ne(universe.spot.keys())
        || snapshot.linear.keys().ne(universe.linear.keys())
    {
        return Err(Error::InvalidSnapshot);
    }

    let mut expiry = evidence_expiry(
        snapshot.observed_at,

        now,

        universe.max_age_seconds,
    )?;

    for (asset, units) in &universe.spot {
        let state = &snapshot.spot[asset];

        if state.units != *units
            || state.mark_ticks == 0
            || state.mark_observed_at == 0
            || state.available_lots > state.position_lots
        {
            return Err(Error::InvalidSnapshot);
        }

        expiry = expiry.min(evidence_expiry(
            state.mark_observed_at,

            now,

            universe.max_age_seconds,
        )?);
    }

    for holding in snapshot.linear.values() {
        if holding.mark.observed_at == 0 {
            return Err(Error::InvalidSnapshot);
        }
    }

    Ok(expiry)
}

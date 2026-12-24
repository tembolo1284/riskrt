use std::collections::BTreeMap;

use crate::LinearInstrumentId;

use super::arithmetic::{
    add,
    mul,
};

use super::{
    BasisError as Error,
    BasisResult,
    BasisSnapshot,
    BasisSummary,
    BasisUniverse,
    summarize_basis,
};

/// User-configured hypothetical gross margin rates.
///
/// These are not sourced from, or validated against,
/// a venue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarginRate {
    pub initial_bps: u32,

    pub maintenance_bps: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarginEstimate {
    pub initial_cents: u128,

    pub maintenance_cents: u128,

    pub collateral_cents: u128,

    pub initial_shortfall_cents: u128,

    pub maintenance_shortfall_cents: u128,
}

pub fn estimate_margin(
    universe: &BasisUniverse,
    snapshot: &BasisSnapshot,
    rates: &BTreeMap<
        LinearInstrumentId,
        MarginRate,
    >,
    now: u64,
) -> BasisResult<MarginEstimate> {
    let summary =
        summarize_basis(universe, snapshot, now)?;

    margin_validated(
        snapshot,

        &summary,

        rates,
    )
}

pub(super) fn margin_validated(
    snapshot: &BasisSnapshot,
    summary: &BasisSummary,
    rates: &BTreeMap<
        LinearInstrumentId,
        MarginRate,
    >,
) -> BasisResult<MarginEstimate> {
    if rates.keys().ne(summary.linear.keys()) {
        return Err(Error::InvalidMargin);
    }

    let mut initial = 0;

    let mut maintenance = 0;

    for (id, exposure) in &summary.linear {
        let rate = rates[id];

        if rate.maintenance_bps == 0
            || rate.initial_bps < rate.maintenance_bps
            || rate.initial_bps > 10_000
        {
            return Err(Error::InvalidMargin);
        }

        // Gross notional is already rounded upward.
        //
        // Round the margin upward independently
        // per contract position.

        let gross = exposure.gross_notional_cents;

        initial = add(
            initial,

            mul(
                gross,

                u128::from(rate.initial_bps),
            )?
            .div_ceil(10_000),
        )?;

        maintenance = add(
            maintenance,

            mul(
                gross,

                u128::from(rate.maintenance_bps),
            )?
            .div_ceil(10_000),
        )?;
    }

    Ok(MarginEstimate {
        initial_cents: initial,

        maintenance_cents: maintenance,

        collateral_cents: snapshot.collateral_cents,

        initial_shortfall_cents:
            initial.saturating_sub(
                snapshot.collateral_cents,
            ),

        maintenance_shortfall_cents:
            maintenance.saturating_sub(
                snapshot.collateral_cents,
            ),
    })
}

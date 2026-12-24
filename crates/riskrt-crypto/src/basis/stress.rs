use std::collections::BTreeMap;

use crate::{
    Asset,
    LinearInstrumentId,
};

use super::arithmetic::{
    normalize,
    shocked_pnl,
    signed_add,
};

use super::{
    BasisError as Error,
    BasisResult,
    BasisSnapshot,
    BasisSummary,
    BasisUniverse,
    summarize_basis,
};

/// Independent relative USD price shocks for every
/// instrument.
///
/// Each shock must be between -100% and +100%,
/// inclusive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StressScenario {
    pub name: String,

    pub spot_bps: BTreeMap<Asset, i32>,

    pub linear_bps: BTreeMap<LinearInstrumentId, i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StressResult {
    pub name: String,

    pub spot_pnl_cents: i128,

    pub linear_pnl_cents: i128,

    pub total_pnl_cents: i128,

    pub loss_cents: u128,
}

pub fn stress_basis(
    universe: &BasisUniverse,
    snapshot: &BasisSnapshot,
    scenario: &StressScenario,
    now: u64,
) -> BasisResult<StressResult> {
    let summary =
        summarize_basis(universe, snapshot, now)?;

    stress_validated(
        snapshot,

        &summary,

        scenario,
    )
}

pub(super) fn stress_validated(
    snapshot: &BasisSnapshot,
    summary: &BasisSummary,
    scenario: &StressScenario,
) -> BasisResult<StressResult> {
    if scenario.name.trim().is_empty()
        || scenario.name.len() > 64
        || scenario.spot_bps.keys().ne(snapshot.spot.keys())
        || scenario.linear_bps.keys().ne(snapshot.linear.keys())
        || scenario
            .spot_bps
            .values()
            .chain(scenario.linear_bps.values())
            .any(|shock| !(-10_000..=10_000).contains(shock))
    {
        return Err(Error::InvalidScenario);
    }

    let mut spot_pnl = 0;

    let mut linear_pnl = 0;

    // --------------------------------------------------
    // 1. Revalue spot positions.
    // --------------------------------------------------

    for (asset, state) in &snapshot.spot {
        let atoms =
            summary.assets[asset].spot_base_atoms;

        let pnl = shocked_pnl(
            atoms,

            state.mark_ticks,

            state.units,

            scenario.spot_bps[asset],
        )?;

        spot_pnl = signed_add(spot_pnl, pnl)?;
    }

    // --------------------------------------------------
    // 2. Revalue linear futures positions.
    // --------------------------------------------------

    for (id, exposure) in &summary.linear {
        let holding = &snapshot.linear[id];

        let atoms = normalize(
            exposure.signed_base_atoms,

            exposure.base_scale,
        )?;

        let pnl = shocked_pnl(
            atoms,

            holding.mark.mark_ticks,

            holding.mark.units,

            scenario.linear_bps[id],
        )?;

        linear_pnl =
            signed_add(linear_pnl, pnl)?;
    }

    // --------------------------------------------------
    // 3. Calculate aggregate scenario P&L.
    // --------------------------------------------------

    let total = signed_add(
        spot_pnl,

        linear_pnl,
    )?;

    Ok(StressResult {
        name: scenario.name.clone(),

        spot_pnl_cents: spot_pnl,

        linear_pnl_cents: linear_pnl,

        total_pnl_cents: total,

        loss_cents: if total < 0 {
            total.unsigned_abs()
        } else {
            0
        },
    })
}

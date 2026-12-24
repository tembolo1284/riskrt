use std::collections::{
    BTreeMap,
    BTreeSet,
};

use crate::{
    Asset,
    LinearInstrumentId,
};

use super::margin::margin_validated;

use super::stress::stress_validated;

use super::{
    BasisError as Error,
    BasisResult,
    BasisSnapshot,
    BasisSummary,
    BasisUniverse,
    MarginEstimate,
    MarginRate,
    StressResult,
    StressScenario,
    summarize_basis,
};

/// Exactly two opposite-direction legs with
/// the same underlying.
///
/// Positive deltas buy/increase long exposure.
/// Negative deltas sell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasisChange {
    pub asset: Asset,

    pub instrument_id: LinearInstrumentId,

    pub spot_lots_delta: i64,

    pub contracts_delta: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BasisLimits {
    pub max_gross_cents: u128,

    pub max_abs_net_delta_cents: u128,

    pub max_stress_loss_cents: u128,

    pub max_initial_margin_cents: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BasisPhase {
    Baseline,

    SpotOnly,

    LinearOnly,

    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breach {
    Gross,

    NetDelta,

    StressLoss,

    InitialMargin,

    InitialCollateral,

    MaintenanceCollateral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseReport {
    pub phase: BasisPhase,

    pub summary: BasisSummary,

    pub stress: Vec<StressResult>,

    pub margin: MarginEstimate,

    pub worst_loss_cents: u128,

    pub breaches: Vec<Breach>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasisReport {
    pub change: BasisChange,

    pub limits: BasisLimits,

    /// Ordered as baseline, spot only,
    /// linear only, both.
    pub phases: [PhaseReport; 4],

    pub all_within_limits: bool,
}

fn project(
    original: &BasisSnapshot,
    change: &BasisChange,
    phase: BasisPhase,
) -> BasisResult<BasisSnapshot> {
    let mut next = original.clone();

    // --------------------------------------------------
    // Project spot inventory changes.
    // --------------------------------------------------

    if matches!(
        phase,
        BasisPhase::SpotOnly | BasisPhase::Both
    ) {
        let spot = next
            .spot
            .get_mut(&change.asset)
            .ok_or(Error::InvalidPackage)?;

        if change.spot_lots_delta < 0 {
            let lots =
                change.spot_lots_delta.unsigned_abs();

            if lots > spot.available_lots {
                return Err(Error::InsufficientSpot);
            }

            spot.available_lots -= lots;

            spot.position_lots = spot
                .position_lots
                .checked_sub(lots)
                .ok_or(Error::Overflow)?;
        } else {
            spot.position_lots = spot
                .position_lots
                .checked_add(
                    change.spot_lots_delta.unsigned_abs(),
                )
                .ok_or(Error::Overflow)?;

            // New buys are not assumed available
            // or settled for sale.
        }
    }

    // --------------------------------------------------
    // Project signed futures contract changes.
    // --------------------------------------------------

    if matches!(
        phase,
        BasisPhase::LinearOnly | BasisPhase::Both
    ) {
        let holding = next
            .linear
            .get_mut(&change.instrument_id)
            .ok_or(Error::InvalidPackage)?;

        holding.position.contracts = holding
            .position
            .contracts
            .checked_add(change.contracts_delta)
            .ok_or(Error::Overflow)?;
    }

    Ok(next)
}

fn assess_phase(
    phase: BasisPhase,
    summary: BasisSummary,
    stress: Vec<StressResult>,
    margin: MarginEstimate,
    limits: &BasisLimits,
) -> PhaseReport {
    let worst = stress
        .iter()
        .map(|row| row.loss_cents)
        .max()
        .unwrap_or(0);

    let mut breaches = Vec::new();

    if summary.gross_cents > limits.max_gross_cents {
        breaches.push(Breach::Gross);
    }

    if summary.absolute_net_spot_delta_cents
        > limits.max_abs_net_delta_cents
    {
        breaches.push(Breach::NetDelta);
    }

    if worst > limits.max_stress_loss_cents {
        breaches.push(Breach::StressLoss);
    }

    if margin.initial_cents
        > limits.max_initial_margin_cents
    {
        breaches.push(Breach::InitialMargin);
    }

    if margin.initial_shortfall_cents > 0 {
        breaches.push(Breach::InitialCollateral);
    }

    if margin.maintenance_shortfall_cents > 0 {
        breaches.push(Breach::MaintenanceCollateral);
    }

    PhaseReport {
        phase,

        summary,

        stress,

        margin,

        worst_loss_cents: worst,

        breaches,
    }
}

/// Diagnostic endpoint analysis.
///
/// This does not reserve resources, project cash
/// settlement, guarantee every partial-fill path,
/// or issue an approval.
pub fn evaluate_package(
    universe: &BasisUniverse,
    snapshot: &BasisSnapshot,
    change: &BasisChange,
    scenarios: &[StressScenario],
    rates: &BTreeMap<
        LinearInstrumentId,
        MarginRate,
    >,
    limits: &BasisLimits,
    now: u64,
) -> BasisResult<BasisReport> {
    // Validate the real snapshot before projecting
    // hypothetical changes.

    let baseline =
        summarize_basis(universe, snapshot, now)?;

    let spec = universe
        .linear
        .get(&change.instrument_id)
        .ok_or(Error::InvalidPackage)?;

    if change.asset != spec.asset
        || change.spot_lots_delta == 0
        || change.contracts_delta == 0
        || (change.spot_lots_delta < 0)
            == (change.contracts_delta < 0)
    {
        return Err(Error::InvalidPackage);
    }

    let names: BTreeSet<_> = scenarios
        .iter()
        .map(|row| row.name.as_str())
        .collect();

    if scenarios.is_empty()
        || scenarios.len() > 64
        || names.len() != scenarios.len()
    {
        return Err(Error::InvalidScenario);
    }

    // --------------------------------------------------
    // Assess one portfolio state.
    // --------------------------------------------------

    let evaluate =
        |phase,
         state: &BasisSnapshot,
         summary|
         -> BasisResult<PhaseReport> {
            let stress = scenarios
                .iter()
                .map(|scenario| {
                    stress_validated(
                        state,

                        &summary,

                        scenario,
                    )
                })
                .collect::<BasisResult<Vec<_>>>()?;

            let margin = margin_validated(
                state,

                &summary,

                rates,
            )?;

            Ok(assess_phase(
                phase,

                summary,

                stress,

                margin,

                limits,
            ))
        };

    // --------------------------------------------------
    // Build and assess a hypothetical fill endpoint.
    // --------------------------------------------------

    let project_phase =
        |phase| -> BasisResult<PhaseReport> {
            let state = project(
                snapshot,

                change,

                phase,
            )?;

            let summary = summarize_basis(
                universe,

                &state,

                now,
            )?;

            evaluate(
                phase,

                &state,

                summary,
            )
        };

    // --------------------------------------------------
    // Evaluate all four endpoints.
    // --------------------------------------------------

    let phases = [
        evaluate(
            BasisPhase::Baseline,

            snapshot,

            baseline,
        )?,

        project_phase(BasisPhase::SpotOnly)?,

        project_phase(BasisPhase::LinearOnly)?,

        project_phase(BasisPhase::Both)?,
    ];

    let all_within_limits = phases
        .iter()
        .all(|phase| phase.breaches.is_empty());

    Ok(BasisReport {
        change: change.clone(),

        limits: *limits,

        phases,

        all_within_limits,
    })
}

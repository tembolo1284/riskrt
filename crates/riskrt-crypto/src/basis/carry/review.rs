use std::collections::BTreeMap;

use crate::LinearContractKind;

use crate::basis::{
    BasisSnapshot, BasisSummary, BasisUniverse, PhaseReport, evaluate_package, summarize_basis,
};

use super::collateral::collateral_case;

use super::financing::{financing_at, validate_rate};

use super::funding::{funding_at, validate_schedule};

use super::math::{add, difference};

use super::{
    CarryBreach, CarryError as Error, CarryEstimate, CarryPackageReport, CarryPhase, CarryPlan,
    CarryResult, CarryReviewSpec, MAX_HORIZON_SECONDS,
};

fn validate_plan(
    universe: &BasisUniverse,
    plan: &CarryPlan,
    now: u64,
    valid_until: u64,
) -> CarryResult<u64> {
    let duration = plan
        .end_at
        .checked_sub(plan.start_at)
        .ok_or(Error::InvalidHorizon)?;

    if plan.start_at != now || duration == 0 || duration > MAX_HORIZON_SECONDS {
        return Err(Error::InvalidHorizon);
    }

    // Funding forecasts must correspond exactly
    // to our configured perpetual contracts.

    let perps = universe
        .linear
        .iter()
        .filter(|(_, spec)| spec.kind == LinearContractKind::Perpetual)
        .map(|(id, _)| id);

    if plan.funding.keys().ne(perps) {
        return Err(Error::InvalidFunding);
    }

    // Require explicitly configured financing rates
    // for every spot asset, including flat positions.

    if plan.financing.keys().ne(universe.spot.keys()) {
        return Err(Error::InvalidFinancing);
    }

    let mut expiry = valid_until;

    // Contract settlement and delivery are not yet
    // modeled. Do not extrapolate beyond expiry.

    for spec in universe.linear.values() {
        if spec.kind.expires_at().is_some_and(|end| end <= plan.end_at) {
            return Err(Error::DatedExpiry);
        }
    }

    // Funding forecasts must be fresh.

    for schedule in plan.funding.values() {
        expiry = expiry.min(validate_schedule(
            schedule,
            now,
            plan.end_at,
            universe.max_age_seconds,
        )?);
    }

    // Financing evidence must also be fresh.

    for rate in plan.financing.values() {
        expiry = expiry.min(validate_rate(*rate, now, universe.max_age_seconds)?);
    }

    Ok(expiry)
}

fn carry_validated(
    snapshot: &BasisSnapshot,
    summary: &BasisSummary,
    plan: &CarryPlan,
    valid_until: u64,
) -> CarryResult<CarryEstimate> {
    let mut funding = BTreeMap::new();

    let mut financing = BTreeMap::new();

    let mut debit = 0;

    let mut credit = 0;

    let mut finance = 0;

    // --------------------------------------------------
    // 1. Funding forecasts.
    // --------------------------------------------------

    for (id, schedule) in &plan.funding {
        let row = funding_at(
            &summary.linear[id],
            &snapshot.linear[id].mark,
            schedule,
            10_000,
        )?;

        debit = add(debit, row.debit_cents)?;

        credit = add(credit, row.credit_cents)?;

        funding.insert(id.clone(), row);
    }

    // --------------------------------------------------
    // 2. Spot financing forecasts.
    // --------------------------------------------------

    for (asset, rate) in &plan.financing {
        let charge = financing_at(
            &summary.assets[asset],
            &snapshot.spot[asset],
            *rate,
            plan.end_at - plan.start_at,
        )?;

        finance = add(finance, charge)?;

        financing.insert(*asset, charge);
    }

    // --------------------------------------------------
    // 3. Gross and net forecast carry.
    // --------------------------------------------------

    let gross = add(debit, finance)?;

    Ok(CarryEstimate {
        valid_until: valid_until.min(summary.valid_until),

        end_at: plan.end_at,

        funding,

        financing,

        funding_debit_cents: debit,

        funding_credit_cents: credit,

        financing_debit_cents: finance,

        gross_debit_cents: gross,

        net_carry_cents: difference(credit, gross)?,
    })
}

pub fn estimate_carry(
    universe: &BasisUniverse,
    snapshot: &BasisSnapshot,
    plan: &CarryPlan,
    now: u64,
) -> CarryResult<CarryEstimate> {
    let summary = summarize_basis(universe, snapshot, now)?;

    let expiry = validate_plan(universe, plan, now, summary.valid_until)?;

    carry_validated(snapshot, &summary, plan, expiry)
}

fn phase_report(
    snapshot: &BasisSnapshot,
    basis: PhaseReport,
    spec: &CarryReviewSpec<'_>,
    expiry: u64,
) -> CarryResult<CarryPhase> {
    let carry = carry_validated(snapshot, &basis.summary, spec.plan, expiry)?;

    let mut collateral = Vec::with_capacity(spec.scenarios.len() + 1);

    // Always include the unshocked case, followed
    // by every configured market stress scenario.

    for scenario in std::iter::once(None).chain(spec.scenarios.iter().map(Some)) {
        collateral.push(collateral_case(
            snapshot,
            &basis.summary,
            spec.plan,
            &carry,
            spec.rates,
            scenario,
            spec.limits.collateral_buffer_cents,
        )?);
    }

    let limits = spec.limits;

    let mut breaches = Vec::new();

    // --------------------------------------------------
    // 1. Financing limits.
    // --------------------------------------------------

    if carry.financing_debit_cents > limits.max_financing_debit_cents {
        breaches.push(CarryBreach::Financing);
    }

    // --------------------------------------------------
    // 2. Funding and gross carry limits.
    // --------------------------------------------------

    let worst_reserve = collateral
        .iter()
        .map(|row| row.funding_reserve_cents)
        .max()
        .unwrap_or(0);

    if worst_reserve > limits.max_funding_reserve_cents {
        breaches.push(CarryBreach::FundingReserve);
    }

    if add(worst_reserve, carry.financing_debit_cents)? > limits.max_gross_carry_debit_cents {
        breaches.push(CarryBreach::GrossCarryDebit);
    }

    // --------------------------------------------------
    // 3. Stressed initial collateral limits.
    // --------------------------------------------------

    if collateral
        .iter()
        .any(|row| row.initial_required_cents > limits.max_stressed_initial_required_cents)
    {
        breaches.push(CarryBreach::StressedInitialLimit);
    }

    // --------------------------------------------------
    // 4. Actual modeled shortfalls.
    // --------------------------------------------------

    if collateral.iter().any(|row| row.initial_shortfall_cents > 0) {
        breaches.push(CarryBreach::InitialShortfall);
    }

    if collateral
        .iter()
        .any(|row| row.maintenance_shortfall_cents > 0)
    {
        breaches.push(CarryBreach::MaintenanceShortfall);
    }

    Ok(CarryPhase {
        phase: basis.phase,

        basis,

        carry,

        collateral,

        breaches,
    })
}

/// Evaluate the original basis limits plus forecast
/// carry and stressed collateral at every endpoint.
///
/// Does not reserve resources or authorize execution.
pub fn review_carry_package(
    universe: &BasisUniverse,
    snapshot: &BasisSnapshot,
    spec: &CarryReviewSpec<'_>,
    now: u64,
) -> CarryResult<CarryPackageReport> {
    let report = evaluate_package(
        universe,
        snapshot,
        spec.change,
        spec.scenarios,
        spec.rates,
        spec.basis_limits,
        now,
    )?;

    let [baseline, spot, linear, both] = report.phases;

    let expiry = validate_plan(universe, spec.plan, now, baseline.summary.valid_until)?;

    let phases = [
        phase_report(snapshot, baseline, spec, expiry)?,
        phase_report(snapshot, spot, spec, expiry)?,
        phase_report(snapshot, linear, spec, expiry)?,
        phase_report(snapshot, both, spec, expiry)?,
    ];

    // Every original basis check and every new
    // carry/collateral check must pass.

    let all_within_limits = phases
        .iter()
        .all(|p| p.basis.breaches.is_empty() && p.breaches.is_empty());

    let valid_until = phases
        .iter()
        .map(|p| p.carry.valid_until)
        .min()
        .ok_or(Error::InvalidHorizon)?;

    Ok(CarryPackageReport {
        change: spec.change.clone(),

        basis_limits: *spec.basis_limits,

        limits: *spec.limits,

        plan: spec.plan.clone(),

        scenarios: spec.scenarios.to_vec(),

        rates: spec.rates.clone(),

        phases,

        valid_until,

        all_within_limits,
    })
}

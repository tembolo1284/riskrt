//! Existing portfolio obligations survive release of an unsubmitted package.
use super::{CarryPlan, CarryResult, collateral::collateral_case, estimate_carry};
use crate::LinearInstrumentId;
use crate::basis::{
    BasisError, BasisSnapshot, BasisUniverse, MarginRate, StressScenario, margin::margin_validated,
    stress::stress_validated, summarize_basis,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn floor(
    u: &BasisUniverse,
    s: &BasisSnapshot,
    plan: &CarryPlan,
    shocks: &[StressScenario],
    rates: &BTreeMap<LinearInstrumentId, MarginRate>,
    buffer: u128,
) -> CarryResult<(u128, u64)> {
    let now = plan.start_at;
    let summary = summarize_basis(u, s, now)?;
    let carry = estimate_carry(u, s, plan, now)?;
    margin_validated(s, &summary, rates)?;
    if !(1..=64).contains(&shocks.len()) {
        return Err(BasisError::InvalidScenario.into());
    }
    let mut names = BTreeSet::new();
    let mut peak = 0;
    for case in std::iter::once(None).chain(shocks.iter().map(Some)) {
        if let Some(shock) = case {
            if !names.insert(&shock.name) {
                return Err(BasisError::InvalidScenario.into());
            }
            stress_validated(s, &summary, shock)?;
        }
        let row = collateral_case(s, &summary, plan, &carry, rates, case, buffer)?;
        peak = peak.max(
            row.initial_required_cents
                .max(row.maintenance_required_cents),
        );
    }
    Ok((peak, carry.valid_until.min(plan.end_at)))
}

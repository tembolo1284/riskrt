use std::collections::BTreeMap;

use crate::{LinearExposure, LinearInstrumentId, LinearMark};

use crate::basis::{BasisSnapshot, BasisSummary, MarginRate, StressScenario};

use super::funding::funding_at;

use super::math::{add, ratio};

use super::{
    CarryError as Error, CarryEstimate, CarryPlan, CarryResult, CollateralCase, CollateralStress,
};

fn stressed_notional(
    exposure: &LinearExposure,
    mark: &LinearMark,
    factor: u128,
) -> CarryResult<u128> {
    ratio(
        [
            exposure.signed_base_atoms.unsigned_abs(),
            u128::from(mark.mark_ticks),
            u128::from(mark.units.price_atoms),
            100,
            factor,
        ],
        [
            10_u128.pow(exposure.base_scale),
            10_u128.pow(mark.units.price_scale),
            10_000,
        ],
        true,
    )
}

fn adverse_loss(exposure: &LinearExposure, mark: &LinearMark, shock: i32) -> CarryResult<u128> {
    let adverse = (exposure.signed_base_atoms > 0 && shock < 0)
        || (exposure.signed_base_atoms < 0 && shock > 0);

    if !adverse {
        return Ok(0);
    }

    // The factor here is the absolute price CHANGE
    // in basis points, not a price level.

    stressed_notional(exposure, mark, u128::from(shock.unsigned_abs()))
}

/// Called only with a validated basis report,
/// carry plan, shocks and margin rates.
///
/// Revalue each derivative separately.
///
/// Never include spot gains or favorable derivative
/// P&L as new eligible collateral.
pub(super) fn collateral_case(
    snapshot: &BasisSnapshot,
    summary: &BasisSummary,
    plan: &CarryPlan,
    carry: &CarryEstimate,
    rates: &BTreeMap<LinearInstrumentId, MarginRate>,
    scenario: Option<&StressScenario>,
    buffer: u128,
) -> CarryResult<CollateralStress> {
    let mut gross = 0;

    let mut loss = 0;

    let mut reserve = 0;

    let mut initial = 0;

    let mut maintenance = 0;

    for (id, exposure) in &summary.linear {
        let mark = &snapshot.linear[id].mark;

        let shock = scenario.map_or(0, |s| s.linear_bps[id]);

        let factor = u128::try_from(10_000_i64 + i64::from(shock)).map_err(|_| Error::Overflow)?;

        // ----------------------------------------------
        // 1. Stressed derivative gross exposure.
        // ----------------------------------------------

        let marked = stressed_notional(exposure, mark, factor)?;

        gross = add(gross, marked)?;

        // ----------------------------------------------
        // 2. Adverse variation loss.
        // ----------------------------------------------

        loss = add(loss, adverse_loss(exposure, mark, shock)?)?;

        // ----------------------------------------------
        // 3. Recalculate gross margin.
        // ----------------------------------------------

        let rate = rates[id];

        initial = add(
            initial,
            ratio([marked, u128::from(rate.initial_bps)], [10_000], true)?,
        )?;

        maintenance = add(
            maintenance,
            ratio([marked, u128::from(rate.maintenance_bps)], [10_000], true)?,
        )?;

        // ----------------------------------------------
        // 4. Recalculate funding debit reserves.
        // ----------------------------------------------

        if let Some(schedule) = plan.funding.get(id) {
            let shocked = funding_at(exposure, mark, schedule, factor)?;

            let base = carry.funding[id].debit_cents;

            // Do not release baseline funding reserves
            // simply because one scenario has lower prices.
            //
            // Forecast credits never offset these debits.

            reserve = add(reserve, base.max(shocked.debit_cents))?;
        }
    }

    // --------------------------------------------------
    // 5. Compute total stressed collateral requirements.
    // --------------------------------------------------

    let burden = add(add(loss, reserve)?, buffer)?;

    let initial_required = add(initial, burden)?;

    let maintenance_required = add(maintenance, burden)?;

    let available = snapshot.collateral_cents;

    Ok(CollateralStress {
        case: scenario.map_or(CollateralCase::Unshocked, |s| {
            CollateralCase::Scenario(s.name.clone())
        }),

        gross_derivative_cents: gross,

        variation_loss_cents: loss,

        funding_reserve_cents: reserve,

        buffer_cents: buffer,

        initial_margin_cents: initial,

        maintenance_margin_cents: maintenance,

        available_cents: available,

        initial_required_cents: initial_required,

        maintenance_required_cents: maintenance_required,

        initial_shortfall_cents: initial_required.saturating_sub(available),

        maintenance_shortfall_cents: maintenance_required.saturating_sub(available),
    })
}

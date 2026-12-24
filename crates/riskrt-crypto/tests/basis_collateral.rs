#[path = "support/carry.rs"]
mod support;

use riskrt_crypto::basis::carry::*;

#[test]
fn stress_revalues_margin_and_debit_reserve() {
    let f = support::fixture(-1_000);

    let report = f.review().unwrap();

    assert!(report.all_within_limits);

    let both = &report.phases[3];

    let unshocked = &both.collateral[0];

    let up = &both.collateral[1];

    assert_eq!(unshocked.case, CollateralCase::Unshocked,);

    assert_eq!(unshocked.initial_required_cents, 9_873,);

    assert_eq!(up.gross_derivative_cents, 100_100,);

    assert_eq!(up.variation_loss_cents, 9_100,);

    assert_eq!(up.initial_margin_cents, 10_010,);

    assert_eq!(up.maintenance_margin_cents, 5_005,);

    assert_eq!(up.funding_reserve_cents, 303,);

    assert_eq!(up.initial_required_cents, 19_913,);

    assert_eq!(up.maintenance_required_cents, 14_908,);

    assert_eq!(up.initial_shortfall_cents, 0,);
}

#[test]
fn positive_funding_does_not_reduce_required_collateral() {
    let f = support::fixture(1_000);

    let report = f.review().unwrap();

    let both = &report.phases[3];

    assert_eq!(both.carry.funding_credit_cents, 273,);

    assert_eq!(both.collateral[0].initial_required_cents, 9_600,);

    assert_eq!(both.collateral[1].initial_required_cents, 19_610,);

    assert_eq!(both.collateral[1].funding_reserve_cents, 0,);
}

#[test]
fn lower_mark_does_not_release_baseline_funding_reserve() {
    let f = support::fixture(-1_000);

    let report = f.review().unwrap();

    let down = &report.phases[3].collateral[2];

    assert_eq!(down.variation_loss_cents, 0,);

    assert_eq!(down.gross_derivative_cents, 81_900,);

    assert_eq!(down.funding_reserve_cents, 273,);

    assert_eq!(down.initial_required_cents, 8_963,);
}

#[test]
fn spot_gain_is_not_derivative_collateral() {
    let f = support::fixture(-1_000);

    let report = f.review().unwrap();

    let linear = &report.phases[2];

    let both = &report.phases[3];

    // The spot leg gains $90 in the parallel-up
    // scenario, but that gain is not eligible
    // derivative collateral.

    assert_eq!(both.basis.stress[0].spot_pnl_cents, 9_000,);

    assert_eq!(linear.collateral[1], both.collateral[1],);
}

#[test]
fn stressed_shortfall_blocks_even_if_base_margin_passes() {
    let mut f = support::fixture(-1_000);

    f.base.snapshot.collateral_cents = 19_800;

    let report = f.review().unwrap();

    assert!(!report.all_within_limits);

    let both = &report.phases[3];

    assert!(both.basis.breaches.is_empty());

    assert_eq!(both.collateral[0].initial_shortfall_cents, 0,);

    assert_eq!(both.collateral[1].initial_shortfall_cents, 113,);

    assert_eq!(both.breaches, vec![CarryBreach::InitialShortfall],);
}

#[test]
fn maintenance_and_initial_shortfalls_are_separate() {
    let mut f = support::fixture(-1_000);

    f.base.snapshot.collateral_cents = 14_000;

    let report = f.review().unwrap();

    let both = &report.phases[3];

    assert_eq!(both.collateral[1].maintenance_shortfall_cents, 908,);

    assert_eq!(both.collateral[1].initial_shortfall_cents, 5_913,);

    assert!(both.breaches.contains(&CarryBreach::MaintenanceShortfall));

    assert!(both.breaches.contains(&CarryBreach::InitialShortfall));
}

#[test]
fn carry_limits_test_stress_not_only_baseline() {
    let mut f = support::fixture(-1_000);

    f.limits.max_funding_reserve_cents = 302;

    f.limits.max_gross_carry_debit_cents = 327;

    f.limits.max_financing_debit_cents = 24;

    f.limits.max_stressed_initial_required_cents = 19_912;

    let report = f.review().unwrap();

    assert_eq!(
        report.phases[3].breaches,
        vec![
            CarryBreach::Financing,
            CarryBreach::FundingReserve,
            CarryBreach::GrossCarryDebit,
            CarryBreach::StressedInitialLimit,
        ],
    );
}

#[test]
fn previous_basis_limits_remain_enforced() {
    let mut f = support::fixture(1_000);

    f.base.limits.max_abs_net_delta_cents = 89_999;

    let report = f.review().unwrap();

    assert!(!report.all_within_limits);

    assert!(report.phases[3].breaches.is_empty());

    assert!(report.phases[3].basis.breaches.is_empty());

    assert!(!report.phases[1].basis.breaches.is_empty());

    assert!(!report.phases[2].basis.breaches.is_empty());
}

#[test]
fn favorable_derivative_pnl_does_not_offset_adverse_variation() {
    use riskrt_crypto::LinearInstrumentId;

    let mut f = support::fixture(-1_000);

    let old = f.base.change.instrument_id.clone();

    let id = LinearInstrumentId::new("synthetic-paper", "BTC-PERP-OTHER");

    // Introduce a second derivative position with
    // opposite directional exposure.

    let mut spec = f.base.universe.linear[&old].clone();

    spec.instrument_id = id.clone();

    f.base.universe.linear.insert(id.clone(), spec);

    let mut holding = f.base.snapshot.linear[&old].clone();

    holding.position.instrument_id = id.clone();

    holding.position.contracts = 1;

    holding.mark.instrument_id = id.clone();

    f.base.snapshot.linear.insert(id.clone(), holding);

    let mut schedule = f.plan.funding[&old].clone();

    schedule.rates_ppm.fill(0);

    f.plan.funding.insert(id.clone(), schedule);

    let rate = f.base.rates[&old];

    f.base.rates.insert(id.clone(), rate);

    for scenario in &mut f.base.scenarios {
        let shock = scenario.linear_bps[&old];

        scenario.linear_bps.insert(id.clone(), shock);
    }

    let report = f.review().unwrap();

    let both = &report.phases[3];

    // Derivative stress P&L nets to zero, but losses
    // on one position still require collateral.

    assert_eq!(both.basis.stress[0].linear_pnl_cents, 0,);

    assert_eq!(both.collateral[1].variation_loss_cents, 9_100,);

    assert_eq!(both.collateral[1].gross_derivative_cents, 200_200,);

    assert_eq!(both.collateral[1].initial_margin_cents, 20_020,);
}

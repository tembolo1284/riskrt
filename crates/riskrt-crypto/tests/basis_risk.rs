#[path = "support/basis.rs"]
mod support;

use riskrt_crypto::basis::*;

use riskrt_crypto::{
    Asset,
    LinearContractKind,
    LinearRiskError,
    Reject,
};

use support::{
    Fixture,
    fixture,
};

fn evaluate(
    f: &Fixture,
) -> BasisResult<BasisReport> {
    evaluate_package(
        &f.universe,

        &f.snapshot,

        &f.change,

        &f.scenarios,

        &f.rates,

        &f.limits,

        f.now,
    )
}

#[test]
fn basis_package_has_exact_delta_and_gross() {
    let f = fixture();

    let report = evaluate(&f).unwrap();

    assert!(report.all_within_limits);

    let [baseline, spot, linear, both] =
        report.phases;

    assert_eq!(
        baseline.phase,
        BasisPhase::Baseline,
    );

    assert_eq!(baseline.summary.gross_cents, 0);

    assert_eq!(spot.summary.gross_cents, 90_000);

    assert_eq!(linear.summary.gross_cents, 91_000);

    assert_eq!(both.summary.gross_cents, 181_000);

    assert_eq!(
        spot.summary.absolute_net_spot_delta_cents,
        90_000,
    );

    assert_eq!(
        linear.summary.absolute_net_spot_delta_cents,
        90_000,
    );

    assert_eq!(
        both.summary.absolute_net_spot_delta_cents,
        0,
    );

    let btc = &both.summary.assets[&Asset::Btc];

    assert_eq!(
        btc.spot_base_atoms,
        10_000_000_000_000_000,
    );

    assert_eq!(
        btc.linear_base_atoms,
        -10_000_000_000_000_000,
    );

    assert_eq!(btc.net_base_atoms, 0);

    assert_eq!(both.summary.valid_until, 1_006);

    assert_eq!(
        f.snapshot.spot[&Asset::Btc].position_lots,
        0,
    );
}

#[test]
fn net_zero_does_not_mean_zero_basis_pnl() {
    let f = fixture();

    let report = evaluate(&f).unwrap();

    let both = &report.phases[3];

    assert_eq!(
        both.stress[0].total_pnl_cents,
        -100,
    );

    assert_eq!(
        both.stress[1].total_pnl_cents,
        100,
    );

    assert_eq!(
        both.stress[2].spot_pnl_cents,
        -9_000,
    );

    assert_eq!(
        both.stress[2].linear_pnl_cents,
        -9_100,
    );

    assert_eq!(
        both.worst_loss_cents,
        18_100,
    );

    assert_eq!(
        report.phases[1].worst_loss_cents,
        9_000,
    );

    assert_eq!(
        report.phases[2].worst_loss_cents,
        9_100,
    );
}

#[test]
fn endpoint_delta_limits_are_inclusive_and_cover_leg_risk() {
    let mut f = fixture();

    f.limits.max_abs_net_delta_cents = 89_999;

    let report = evaluate(&f).unwrap();

    assert!(!report.all_within_limits);

    assert_eq!(
        report.phases[1].breaches,
        vec![Breach::NetDelta],
    );

    assert_eq!(
        report.phases[2].breaches,
        vec![Breach::NetDelta],
    );

    assert!(report.phases[3].breaches.is_empty());
}

#[test]
fn margin_uses_gross_derivative_notional() {
    let mut f = fixture();

    f.snapshot.collateral_cents = 9_000;

    let report = evaluate(&f).unwrap();

    let margin = &report.phases[3].margin;

    assert_eq!(margin.initial_cents, 9_100);

    assert_eq!(margin.maintenance_cents, 4_550);

    assert_eq!(margin.initial_shortfall_cents, 100);

    assert_eq!(margin.maintenance_shortfall_cents, 0);

    assert_eq!(
        report.phases[3].breaches,
        vec![Breach::InitialCollateral],
    );
}

#[test]
fn all_configured_limits_are_independent() {
    let mut f = fixture();

    f.snapshot.collateral_cents = 4_000;

    f.limits = BasisLimits {
        max_gross_cents: 180_999,

        max_abs_net_delta_cents: 90_000,

        max_stress_loss_cents: 18_099,

        max_initial_margin_cents: 9_099,
    };

    let both =
        &evaluate(&f).unwrap().phases[3].breaches;

    assert_eq!(
        both,

        &[
            Breach::Gross,

            Breach::StressLoss,

            Breach::InitialMargin,

            Breach::InitialCollateral,

            Breach::MaintenanceCollateral,
        ],
    );
}

#[test]
fn validates_market_age_and_contract_expiry() {
    let mut f = fixture();

    f.now = 1_005;

    assert!(evaluate(&f).is_ok());

    f.now = 1_006;

    assert_eq!(
        evaluate(&f),

        Err(BasisError::Risk(
            Reject::StaleEvidence,
        )),
    );

    f.now = 999;

    assert_eq!(
        evaluate(&f),

        Err(BasisError::Risk(
            Reject::FutureEvidence,
        )),
    );

    f.now = 1_000;

    f.universe
        .linear
        .get_mut(&f.change.instrument_id)
        .unwrap()
        .kind = LinearContractKind::Dated {
        expires_at: 1_001,
    };

    assert_eq!(
        evaluate(&f)
            .unwrap()
            .phases[3]
            .summary
            .valid_until,

        1_001,
    );

    f.now = 1_001;

    assert_eq!(
        evaluate(&f),

        Err(BasisError::Linear(
            LinearRiskError::ContractExpired,
        )),
    );
}

#[test]
fn rejects_wrong_scope_and_incomplete_evidence() {
    let mut f = fixture();

    f.snapshot.portfolio_id = "other".into();

    assert_eq!(
        evaluate(&f),

        Err(BasisError::WrongPortfolio),
    );

    f.snapshot.portfolio_id =
        f.universe.portfolio_id.clone();

    f.snapshot.complete_and_idle = false;

    assert_eq!(
        evaluate(&f),

        Err(BasisError::Incomplete),
    );

    f.snapshot.complete_and_idle = true;

    f.snapshot.linear.clear();

    assert_eq!(
        evaluate(&f),

        Err(BasisError::InvalidSnapshot),
    );
}

#[test]
fn rejects_instrument_unit_mismatch() {
    let mut f = fixture();

    let holding = f
        .snapshot
        .linear
        .get_mut(&f.change.instrument_id)
        .unwrap();

    holding.mark.units.price_atoms = 2;

    assert_eq!(
        evaluate(&f),

        Err(BasisError::Linear(
            LinearRiskError::UnitsMismatch,
        )),
    );
}

#[test]
fn rejects_missing_shocks_and_margin_rates() {
    let mut f = fixture();

    f.scenarios[0].linear_bps.clear();

    assert_eq!(
        evaluate(&f),

        Err(BasisError::InvalidScenario),
    );

    f = fixture();

    f.rates.clear();

    assert_eq!(
        evaluate(&f),

        Err(BasisError::InvalidMargin),
    );

    f = fixture();

    f.scenarios.push(f.scenarios[0].clone());

    assert_eq!(
        evaluate(&f),

        Err(BasisError::InvalidScenario),
    );
}

#[test]
fn stress_rounds_gains_down_and_losses_up() {
    let mut f = fixture();

    f.snapshot
        .spot
        .get_mut(&Asset::Btc)
        .unwrap()
        .position_lots = 1;

    let mut scenario =
        f.scenarios[0].clone();

    scenario.spot_bps.insert(
        Asset::Btc,

        10_000,
    );

    let gain = stress_basis(
        &f.universe,

        &f.snapshot,

        &scenario,

        f.now,
    )
    .unwrap();

    assert_eq!(gain.total_pnl_cents, 0);

    scenario.spot_bps.insert(
        Asset::Btc,

        -10_000,
    );

    let loss = stress_basis(
        &f.universe,

        &f.snapshot,

        &scenario,

        f.now,
    )
    .unwrap();

    assert_eq!(loss.total_pnl_cents, -1);

    assert_eq!(loss.loss_cents, 1);
}

#[test]
fn sell_leg_requires_available_inventory() {
    let mut f = fixture();

    f.change.spot_lots_delta = -1_000_000;

    f.change.contracts_delta = 1;

    assert_eq!(
        evaluate(&f),

        Err(BasisError::InsufficientSpot),
    );

    let spot = f
        .snapshot
        .spot
        .get_mut(&Asset::Btc)
        .unwrap();

    spot.position_lots = 1_000_000;

    spot.available_lots = 1_000_000;

    f.snapshot
        .linear
        .get_mut(&f.change.instrument_id)
        .unwrap()
        .position
        .contracts = -1;

    let both =
        &evaluate(&f).unwrap().phases[3].summary;

    assert_eq!(both.gross_cents, 0);
}

#[test]
fn rejects_same_direction_package() {
    let mut f = fixture();

    f.change.contracts_delta = 1;

    assert_eq!(
        evaluate(&f),

        Err(BasisError::InvalidPackage),
    );
}

#[test]
fn checked_overflow_rejects() {
    let mut f = fixture();

    let spot = f
        .snapshot
        .spot
        .get_mut(&Asset::Btc)
        .unwrap();

    spot.units.quantity_atoms = u64::MAX;

    spot.position_lots = u64::MAX;

    f.universe.spot.insert(
        Asset::Btc,

        spot.units,
    );

    assert_eq!(
        evaluate(&f),

        Err(BasisError::Risk(
            Reject::ArithmeticOverflow,
        )),
    );
}

#[test]
fn different_assets_never_cancel_directional_delta() {
    let mut f = fixture();

    let mut eth =
        f.snapshot.spot[&Asset::Btc];

    eth.mark_ticks = 200_000;

    eth.position_lots = 1_000_000;

    f.universe.spot.insert(
        Asset::Eth,

        eth.units,
    );

    f.snapshot.spot.insert(
        Asset::Eth,

        eth,
    );

    f.snapshot
        .linear
        .get_mut(&f.change.instrument_id)
        .unwrap()
        .position
        .contracts = -1;

    let summary = summarize_basis(
        &f.universe,

        &f.snapshot,

        f.now,
    )
    .unwrap();

    assert_eq!(
        summary.assets[&Asset::Btc]
            .net_spot_delta_cents,

        -90_000,
    );

    assert_eq!(
        summary.assets[&Asset::Eth]
            .net_spot_delta_cents,

        2_000,
    );

    assert_eq!(
        summary.absolute_net_spot_delta_cents,

        92_000,
    );
}

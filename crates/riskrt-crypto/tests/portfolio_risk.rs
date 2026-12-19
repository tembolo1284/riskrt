use std::collections::BTreeMap;

use riskrt_crypto::{
    Asset, AssetState, Policy, ProductLimits, Reject, Side, Snapshot, SpotOrder, Units,
    assess_spot, marked_exposure, summarize_portfolio,
};

const NOW: u64 = 1_000;

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const UNITS: Units = Units {
    quantity_atoms: 1,

    quantity_scale: 8,

    price_atoms: 1,

    price_scale: 2,
};

fn limits(max_position_cents: u128) -> ProductLimits {
    ProductLimits {
        units: UNITS,

        max_order_lots: 500_000_000,

        max_order_cents: 50_000,

        max_position_cents,
    }
}

fn state(
    position_lots: u64,
    available_lots: u64,
    mark_ticks: u64,
    mark_observed_at: u64,
) -> AssetState {
    AssetState {
        units: UNITS,

        position_lots,

        available_lots,

        mark_ticks,

        mark_observed_at,
    }
}

fn fixture() -> (Policy, Snapshot) {
    let policy = Policy {
        enabled: true,

        version: 1,

        portfolio_id: PORTFOLIO.to_owned(),

        max_age_seconds: 10,

        max_price_deviation_bps: 100,

        fee_buffer_bps: 100,

        max_gross_position_cents: 200_000,

        products: BTreeMap::from([
            (Asset::Btc, limits(100_000)),
            (Asset::Eth, limits(80_000)),
            (Asset::Sol, limits(40_000)),
        ]),
    };

    // BTC: 0.01 * $90,000 = $900.
    // ETH: 0.20 * $3,000  = $600.
    // SOL: 2.00 * $150    = $300.
    //
    // Gross marked crypto exposure = $1,800.

    let snapshot = Snapshot {
        version: 1,

        portfolio_id: PORTFOLIO.to_owned(),

        observed_at: NOW,

        complete_and_idle: true,

        available_usd_cents: 50_000,

        assets: BTreeMap::from([
            (Asset::Btc, state(1_000_000, 900_000, 9_000_000, NOW - 1)),
            (Asset::Eth, state(20_000_000, 20_000_000, 300_000, NOW - 2)),
            (Asset::Sol, state(200_000_000, 200_000_000, 15_000, NOW - 3)),
        ]),
    };

    (policy, snapshot)
}

#[test]
fn summarizes_btc_eth_sol_exactly() {
    let (policy, snapshot) = fixture();

    let summary = summarize_portfolio(&policy, &snapshot, NOW).unwrap();

    assert_eq!(summary.portfolio_id, PORTFOLIO);

    assert_eq!(summary.policy_version, 1);

    assert_eq!(summary.snapshot_version, 1);

    assert!(summary.policy_enabled);

    assert_eq!(summary.available_usd_cents, 50_000);

    assert_eq!(summary.gross_marked_cents(), 180_000);

    assert_eq!(summary.gross_limit.limit_cents, 200_000);

    assert_eq!(summary.gross_limit.headroom_cents, 20_000);

    assert_eq!(summary.gross_limit.utilization_bps, 9_000);

    assert!(!summary.has_limit_breach());

    let btc = summary.asset(Asset::Btc).unwrap();

    assert_eq!(btc.exposure.marked_position_cents, 90_000);

    assert_eq!(btc.exposure.unavailable_lots, 100_000);

    assert_eq!(btc.concentration_bps, 5_000);

    assert_eq!(btc.position_limit.utilization_bps, 9_000);

    let eth = summary.asset(Asset::Eth).unwrap();

    assert_eq!(eth.exposure.marked_position_cents, 60_000);

    assert_eq!(eth.concentration_bps, 3_334);

    assert_eq!(eth.position_limit.headroom_cents, 20_000);

    let sol = summary.asset(Asset::Sol).unwrap();

    assert_eq!(sol.exposure.marked_position_cents, 30_000);

    assert_eq!(sol.concentration_bps, 1_667);

    assert_eq!(sol.position_limit.headroom_cents, 10_000);

    assert_eq!(summary.valid_until, NOW + 8);
}

#[test]
fn fractional_cent_exposure_is_rounded_up() {
    let tiny = state(1, 1, 1, NOW);

    let exposure = marked_exposure(Asset::Btc, &tiny).unwrap();

    assert_eq!(exposure.marked_position_cents, 1);

    assert!(!exposure.is_flat());
}

#[test]
fn flat_portfolio_has_zero_exposure_and_concentration() {
    let (policy, mut snapshot) = fixture();

    for position in snapshot.assets.values_mut() {
        position.position_lots = 0;

        position.available_lots = 0;
    }

    let summary = summarize_portfolio(&policy, &snapshot, NOW).unwrap();

    assert_eq!(summary.gross_marked_cents(), 0);

    assert_eq!(summary.gross_limit.utilization_bps, 0);

    assert_eq!(summary.gross_limit.headroom_cents, 200_000);

    for risk in summary.assets.values() {
        assert!(risk.exposure.is_flat());

        assert_eq!(risk.concentration_bps, 0);

        assert_eq!(risk.position_limit.utilization_bps, 0);
    }
}

#[test]
fn reports_existing_asset_and_gross_limit_breaches() {
    let (mut policy, snapshot) = fixture();

    policy.max_gross_position_cents = 150_000;

    policy
        .products
        .get_mut(&Asset::Btc)
        .unwrap()
        .max_position_cents = 80_000;

    let summary = summarize_portfolio(&policy, &snapshot, NOW).unwrap();

    assert!(summary.has_limit_breach());

    assert!(summary.gross_limit.is_breached());

    assert_eq!(summary.gross_limit.excess_cents, 30_000);

    assert_eq!(summary.gross_limit.utilization_bps, 12_000);

    let btc = summary.asset(Asset::Btc).unwrap();

    assert!(btc.position_limit.is_breached());

    assert_eq!(btc.position_limit.excess_cents, 10_000);

    assert_eq!(btc.position_limit.utilization_bps, 11_250);
}

#[test]
fn exact_position_and_gross_caps_are_not_breaches() {
    let (mut policy, snapshot) = fixture();

    policy.max_gross_position_cents = 180_000;

    policy
        .products
        .get_mut(&Asset::Btc)
        .unwrap()
        .max_position_cents = 90_000;

    let summary = summarize_portfolio(&policy, &snapshot, NOW).unwrap();

    assert!(!summary.has_limit_breach());

    assert!(summary.gross_limit.is_at_limit());

    assert_eq!(summary.gross_limit.headroom_cents, 0);

    assert!(
        summary
            .asset(Asset::Btc)
            .unwrap()
            .position_limit
            .is_at_limit()
    );
}

#[test]
fn disabled_policy_remains_visible_for_risk_analytics() {
    let (mut policy, snapshot) = fixture();

    policy.enabled = false;

    let summary = summarize_portfolio(&policy, &snapshot, NOW).unwrap();

    assert!(!summary.policy_enabled);

    assert_eq!(summary.gross_marked_cents(), 180_000);

    let order = SpotOrder {
        portfolio_id: PORTFOLIO.to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        lots: 10_000,

        limit_ticks: 9_000_000,
    };

    assert_eq!(
        assess_spot(&policy, &snapshot, &order, NOW,),
        Err(Reject::Disabled)
    );
}

#[test]
fn rejects_incomplete_and_wrong_portfolio_snapshots() {
    let (policy, snapshot) = fixture();

    let mut incomplete = snapshot.clone();

    incomplete.assets.remove(&Asset::Sol);

    assert_eq!(
        summarize_portfolio(&policy, &incomplete, NOW,),
        Err(Reject::InvalidSnapshot)
    );

    let mut busy = snapshot.clone();

    busy.complete_and_idle = false;

    assert_eq!(
        summarize_portfolio(&policy, &busy, NOW,),
        Err(Reject::UnreconciledOrBusy)
    );

    let mut foreign = snapshot.clone();

    foreign.portfolio_id = "different-portfolio".to_owned();

    assert_eq!(
        summarize_portfolio(&policy, &foreign, NOW,),
        Err(Reject::WrongPortfolio)
    );

    let mut invalid = snapshot.clone();

    invalid.version = 0;

    assert_eq!(
        summarize_portfolio(&policy, &invalid, NOW,),
        Err(Reject::InvalidSnapshot)
    );
}

#[test]
fn rejects_mismatched_configured_product_set() {
    let (mut policy, mut snapshot) = fixture();

    policy.products.remove(&Asset::Sol);

    snapshot.assets.remove(&Asset::Btc);

    // Both maps have two rows, but their product sets
    // do not agree.

    assert_eq!(
        summarize_portfolio(&policy, &snapshot, NOW,),
        Err(Reject::InvalidSnapshot)
    );
}

#[test]
fn rejects_stale_or_future_market_evidence() {
    let (policy, snapshot) = fixture();

    let mut stale = snapshot.clone();

    stale.assets.get_mut(&Asset::Sol).unwrap().mark_observed_at = NOW - 11;

    assert_eq!(
        summarize_portfolio(&policy, &stale, NOW,),
        Err(Reject::StaleEvidence)
    );

    let mut future = snapshot.clone();

    future.assets.get_mut(&Asset::Eth).unwrap().mark_observed_at = NOW + 1;

    assert_eq!(
        summarize_portfolio(&policy, &future, NOW,),
        Err(Reject::FutureEvidence)
    );

    let mut stale_snapshot = snapshot.clone();

    stale_snapshot.observed_at = NOW - 11;

    assert_eq!(
        summarize_portfolio(&policy, &stale_snapshot, NOW,),
        Err(Reject::StaleEvidence)
    );
}

#[test]
fn validates_marks_even_when_inventory_is_zero() {
    let (policy, mut snapshot) = fixture();

    let sol = snapshot.assets.get_mut(&Asset::Sol).unwrap();

    sol.position_lots = 0;

    sol.available_lots = 0;

    sol.mark_observed_at = NOW - 11;

    assert_eq!(
        summarize_portfolio(&policy, &snapshot, NOW,),
        Err(Reject::StaleEvidence)
    );
}

#[test]
fn evidence_expiry_is_exclusive() {
    let (policy, snapshot) = fixture();

    let summary = summarize_portfolio(&policy, &snapshot, NOW + 7).unwrap();

    assert_eq!(summary.valid_until, NOW + 8);

    assert!(!summary.is_expired(NOW + 7));

    assert!(summary.is_expired(NOW + 8));

    assert_eq!(
        summarize_portfolio(&policy, &snapshot, NOW + 8,),
        Err(Reject::StaleEvidence)
    );
}

#[test]
fn rejects_invalid_units_inventory_and_marks() {
    let (policy, snapshot) = fixture();

    let mut wrong_units = snapshot.clone();

    wrong_units
        .assets
        .get_mut(&Asset::Btc)
        .unwrap()
        .units
        .quantity_scale = 7;

    assert_eq!(
        summarize_portfolio(&policy, &wrong_units, NOW,),
        Err(Reject::UnitsMismatch)
    );

    let mut invalid_inventory = snapshot.clone();

    let btc = invalid_inventory.assets.get_mut(&Asset::Btc).unwrap();

    btc.available_lots = btc.position_lots + 1;

    assert_eq!(
        summarize_portfolio(&policy, &invalid_inventory, NOW,),
        Err(Reject::InvalidSnapshot)
    );

    let mut invalid_mark = snapshot.clone();

    invalid_mark.assets.get_mut(&Asset::Eth).unwrap().mark_ticks = 0;

    assert_eq!(
        summarize_portfolio(&policy, &invalid_mark, NOW,),
        Err(Reject::InvalidSnapshot)
    );
}

#[test]
fn rejects_invalid_policy_and_arithmetic_overflow() {
    let (mut policy, snapshot) = fixture();

    policy.max_gross_position_cents = 0;

    assert_eq!(
        summarize_portfolio(&policy, &snapshot, NOW,),
        Err(Reject::InvalidPolicy)
    );

    let enormous = AssetState {
        units: Units {
            quantity_atoms: u64::MAX,

            quantity_scale: 0,

            price_atoms: u64::MAX,

            price_scale: 0,
        },

        position_lots: u64::MAX,

        available_lots: u64::MAX,

        mark_ticks: u64::MAX,

        mark_observed_at: NOW,
    };

    assert_eq!(
        marked_exposure(Asset::Btc, &enormous,),
        Err(Reject::ArithmeticOverflow)
    );
}

#[test]
fn marked_exposure_agrees_with_pretrade_projection() {
    let (policy, snapshot) = fixture();

    let summary = summarize_portfolio(&policy, &snapshot, NOW).unwrap();

    let order = SpotOrder {
        portfolio_id: PORTFOLIO.to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        lots: 10_000,

        limit_ticks: 9_000_000,
    };

    let assessment = assess_spot(&policy, &snapshot, &order, NOW).unwrap();

    assert_eq!(assessment.limit_notional_cents, 900);

    assert_eq!(assessment.projected_position_cents, 90_900);

    assert_eq!(assessment.projected_gross_cents, 180_900);

    assert_eq!(
        assessment.projected_gross_cents,
        summary.gross_marked_cents() + 900
    );

    assert_eq!(assessment.valid_until, summary.valid_until);
}

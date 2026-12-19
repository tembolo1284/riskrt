//! Synthetic multi-asset crypto portfolio demonstration.
//!
//! This example does not load credentials, connect to an
//! execution venue or submit any orders.

use std::collections::BTreeMap;
use std::error::Error;

use riskrt_crypto::{
    Asset, AssetState, Policy, PortfolioRiskSummary, ProductLimits, Reject, Side, Snapshot,
    SpotOrder, Units, assess_spot, summarize_portfolio,
};

const NOW: u64 = 1_000;

const PORTFOLIO: &str = "synthetic-crypto-portfolio";

const UNITS: Units = Units {
    quantity_atoms: 1,

    quantity_scale: 8,

    price_atoms: 1,

    price_scale: 2,
};

fn usd(cents: u128) -> String {
    format!("${}.{:02}", cents / 100, cents % 100,)
}

fn percent(bps: u128) -> String {
    format!("{}.{:02}%", bps / 100, bps % 100,)
}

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

fn synthetic_inputs() -> (Policy, Snapshot) {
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

fn print_summary(summary: &PortfolioRiskSummary) {
    println!();

    println!("Portfolio: {}", summary.portfolio_id);

    println!("Policy version: {}", summary.policy_version);

    println!("Snapshot version: {}", summary.snapshot_version);

    println!("Trading enabled: {}", summary.policy_enabled);

    println!("Evidence valid until: {}", summary.valid_until);

    println!("Available USD: {}", usd(summary.available_usd_cents));

    println!();

    println!("Aggregate portfolio risk:");

    println!(
        "  Gross marked exposure: {}",
        usd(summary.gross_marked_cents())
    );

    println!(
        "  Gross exposure limit: {}",
        usd(summary.gross_limit.limit_cents)
    );

    println!(
        "  Gross utilization: {}",
        percent(summary.gross_limit.utilization_bps)
    );

    println!(
        "  Gross remaining headroom: {}",
        usd(summary.gross_limit.headroom_cents)
    );

    println!(
        "  Gross excess exposure: {}",
        usd(summary.gross_limit.excess_cents)
    );

    println!("  Any limit breached: {}", summary.has_limit_breach());

    println!();

    println!("Per-asset portfolio risk:");

    println!(
        "{:<10} {:>12} {:>12} {:>10} {:>14} {:>12}",
        "Product", "Exposure", "Limit", "Usage", "Concentration", "Headroom",
    );

    for (asset, risk) in &summary.assets {
        println!(
            "{:<10} {:>12} {:>12} {:>10} {:>14} {:>12}",
            asset.product(),
            usd(risk.exposure.marked_position_cents),
            usd(risk.position_limit.limit_cents),
            percent(risk.position_limit.utilization_bps),
            percent(risk.concentration_bps),
            usd(risk.position_limit.headroom_cents),
        );
    }

    for (asset, risk) in &summary.assets {
        if risk.position_limit.is_breached() {
            println!(
                "WARNING: {} exceeds position limit by {}",
                asset.product(),
                usd(risk.position_limit.excess_cents),
            );
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("riskrt crypto portfolio risk demonstration");

    println!("============================================");

    println!("Synthetic data only.");

    let (mut policy, snapshot) = synthetic_inputs();

    // --------------------------------------------------------
    // 1. Normal portfolio analytics.
    // --------------------------------------------------------

    println!();

    println!("Scenario 1: Normal portfolio limits");

    let initial = summarize_portfolio(&policy, &snapshot, NOW)?;

    assert_eq!(initial.gross_marked_cents(), 180_000);

    assert_eq!(initial.gross_limit.headroom_cents, 20_000);

    assert!(!initial.has_limit_breach());

    print_summary(&initial);

    // --------------------------------------------------------
    // 2. Hypothetical standalone pre-trade assessment.
    // --------------------------------------------------------

    let order = SpotOrder {
        portfolio_id: PORTFOLIO.to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        lots: 10_000,

        limit_ticks: 9_000_000,
    };

    let assessment = assess_spot(&policy, &snapshot, &order, NOW)?;

    println!();

    println!("Hypothetical BTC pre-trade assessment:");

    println!("  Order notional: {}", usd(assessment.limit_notional_cents));

    println!(
        "  Required USD including fees: {}",
        usd(assessment.required_usd_cents)
    );

    println!(
        "  Projected gross exposure: {}",
        usd(assessment.projected_gross_cents)
    );

    assert_eq!(assessment.projected_gross_cents, 180_900);

    println!("Portfolio and pre-trade exposure agreement: PASSED");

    // --------------------------------------------------------
    // 3. Tighten the hypothetical gross risk limit.
    // --------------------------------------------------------

    policy.version += 1;

    policy.max_gross_position_cents = 150_000;

    println!();

    println!("Scenario 2: Reduced gross exposure limit");

    let breached = summarize_portfolio(&policy, &snapshot, NOW)?;

    assert!(breached.has_limit_breach());

    assert_eq!(breached.gross_limit.excess_cents, 30_000);

    print_summary(&breached);

    assert_eq!(
        assess_spot(&policy, &snapshot, &order, NOW,),
        Err(Reject::GrossPositionLimit)
    );

    println!();

    println!("Additional order rejected: PASSED");

    // --------------------------------------------------------
    // 4. Disable trading while preserving risk visibility.
    // --------------------------------------------------------

    policy.version += 1;

    policy.enabled = false;

    println!();

    println!("Scenario 3: Risk kill switch activated");

    let disabled = summarize_portfolio(&policy, &snapshot, NOW)?;

    assert!(!disabled.policy_enabled);

    assert!(disabled.has_limit_breach());

    assert_eq!(disabled.gross_marked_cents(), 180_000);

    print_summary(&disabled);

    assert_eq!(
        assess_spot(&policy, &snapshot, &order, NOW,),
        Err(Reject::Disabled)
    );

    println!();

    println!("Disabled-policy risk visibility: PASSED");

    println!("Kill-switch order rejection: PASSED");

    // --------------------------------------------------------
    // 5. Demonstration complete.
    // --------------------------------------------------------

    println!();

    println!("Portfolio risk demonstration complete.");

    println!("No Coinbase order was transmitted.");

    Ok(())
}

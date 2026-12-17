//! Offline demonstration of riskrt pre-trade risk assessment
//! followed by Pauli execution preparation.
//!
//! This example uses fictional prices, portfolio identity and
//! account evidence.
//!
//! It does not load credentials, communicate with Coinbase,
//! reserve funds or submit an order.

use std::collections::BTreeMap;
use std::error::Error;
use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;

use pauli_intent::preparation::{ExecutionLimits, prepare_order};

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Snapshot, Units};

use riskrt_pauli::{ReviewContext, ReviewPurpose, review_offline};

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const PROPOSAL: &str = "standalone-btc-proposal-1";
const LEG: &str = "spot-leg";

const NOW: u64 = 1_000;

const UNITS: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

fn build_intent() -> Result<OrderIntent, Box<dyn Error>> {
    let instrument_id = InstrumentId::new("CRYPTO:SPOT:BTC:USD")?;

    let instrument = InstrumentSpec::new(
        instrument_id.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2)?,
        Quantity::new(1)?,
    )?;

    let identity = ExecutionIdentity::new(PROPOSAL, LEG, PORTFOLIO)?;

    let order = NewOrder::new(
        ClientOrderId::new("standalone-btc-order-1")?,
        instrument_id,
        Side::Buy,
        Quantity::new(10_000)?,
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000)?,
        },
        TimeInForce::GoodTillCancelled,
    );

    Ok(OrderIntent::new(identity, order, instrument, true)?)
}

/// Explicitly configured pilot limits.
///
/// Values are fictional and exist for demonstration only.
fn build_policy() -> Policy {
    Policy {
        enabled: true,
        version: 1,
        portfolio_id: PORTFOLIO.to_owned(),

        max_age_seconds: 5,
        max_price_deviation_bps: 100,
        fee_buffer_bps: 100,

        max_gross_position_cents: 1_000,

        products: BTreeMap::from([(
            Asset::Btc,
            ProductLimits {
                units: UNITS,
                max_order_lots: 10_000,
                max_order_cents: 900,
                max_position_cents: 1_000,
            },
        )]),
    }
}

/// Synthetic portfolio containing ten USD and no BTC.
fn build_snapshot() -> Snapshot {
    Snapshot {
        version: 1,
        portfolio_id: PORTFOLIO.to_owned(),
        observed_at: NOW,

        complete_and_idle: true,

        available_usd_cents: 1_000,

        assets: BTreeMap::from([(
            Asset::Btc,
            AssetState {
                units: UNITS,
                position_lots: 0,
                available_lots: 0,
                mark_ticks: 9_000_000,
                mark_observed_at: NOW - 1,
            },
        )]),
    }
}

/// Format integer USD cents without floating point.
fn format_usd(cents: u128) -> String {
    format!("${}.{:02}", cents / 100, cents % 100,)
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("riskrt -> Pauli offline approval demonstration");
    println!("============================================");
    println!();

    // ------------------------------------------------------------
    // 1. Construct the immutable Pauli intent.
    // ------------------------------------------------------------

    let intent = build_intent()?;

    println!("Order intent:");
    println!("  Destination: {}", intent.destination());

    println!("  Product: {}", intent.instrument().destination_symbol());

    println!("  Proposal: {}", intent.identity().proposal_id());

    println!("  Leg: {}", intent.identity().leg_id());

    println!("  Portfolio: {}", intent.identity().portfolio_id());

    println!("  Fingerprint: {}", intent.fingerprint());

    println!();

    // ------------------------------------------------------------
    // 2. Establish independent risk configuration and evidence.
    // ------------------------------------------------------------

    let policy = build_policy();
    let snapshot = build_snapshot();

    println!("Risk configuration:");

    println!(
        "  Available USD: {}",
        format_usd(snapshot.available_usd_cents)
    );

    println!(
        "  Gross position limit: {}",
        format_usd(policy.max_gross_position_cents)
    );

    println!("  Fee buffer: {} bps", policy.fee_buffer_bps);

    println!();

    // ------------------------------------------------------------
    // 3. Establish the standalone review context.
    // ------------------------------------------------------------

    let context = ReviewContext {
        purpose: ReviewPurpose::StandaloneSpot,
        proposal_id: PROPOSAL,
        leg_id: LEG,
        valid_until: NOW + 60,
        approval_ttl_seconds: 30,
    };

    // ------------------------------------------------------------
    // 4. Perform independent risk assessment.
    // ------------------------------------------------------------

    let approved = review_offline(
        &policy,
        &snapshot,
        context,
        &intent,
        ClientOrderId::new("riskrt-offline-approval-1")?,
        NOW,
    )?;

    let assessment = approved.assessment();

    println!("Risk assessment: PASSED");

    println!("  Policy version: {}", assessment.policy_version);

    println!("  Snapshot version: {}", assessment.snapshot_version);

    println!(
        "  Limit notional: {}",
        format_usd(assessment.limit_notional_cents)
    );

    println!(
        "  Conservative notional: {}",
        format_usd(assessment.conservative_order_cents)
    );

    println!(
        "  Required USD: {}",
        format_usd(assessment.required_usd_cents)
    );

    println!(
        "  Projected position lots: {}",
        assessment.projected_position_lots
    );

    println!(
        "  Projected position exposure: {}",
        format_usd(assessment.projected_position_cents)
    );

    println!(
        "  Projected gross exposure: {}",
        format_usd(assessment.projected_gross_cents)
    );

    println!();

    // ------------------------------------------------------------
    // 5. Verify fingerprint-bound approval.
    // ------------------------------------------------------------

    approved.approval().validate(&intent, NOW)?;

    println!("Offline approval:");

    println!("  Approval ID: {}", approved.approval().approval_id());

    println!("  Expires at: {}", approved.expires_at());

    println!(
        "  Effective lifetime: {} seconds",
        approved.expires_at() - NOW
    );

    println!("  Exact intent validation: PASSED");

    println!();

    // ------------------------------------------------------------
    // 6. Prepare the order through Pauli.
    // ------------------------------------------------------------

    let execution_limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(900).unwrap(),
        2,
    )?;

    let prepared = prepare_order(&intent, approved.approval(), &execution_limits, NOW)?;

    println!("Pauli execution preparation: PASSED");

    println!(
        "  Prepared limit notional: {}",
        format_usd(u128::from(prepared.notional_quote_atoms()))
    );

    println!("  Quote accounting scale: {}", prepared.quote_scale());

    println!();

    // ------------------------------------------------------------
    // 7. Verify agreement between both systems.
    // ------------------------------------------------------------

    assert_eq!(
        assessment.limit_notional_cents,
        u128::from(prepared.notional_quote_atoms()),
    );

    assert_eq!(prepared.quote_scale(), 2);

    println!("Cross-system notional agreement: PASSED");
    println!("Offline integration demonstration complete.");
    println!("No Coinbase order was transmitted.");

    Ok(())
}

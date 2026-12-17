//! End-to-end offline stateful risk approval demonstration.
//!
//! All prices, balances, identities and execution outcomes
//! are synthetic.
//!
//! No credentials are loaded and no order is transmitted.

use std::collections::BTreeMap;
use std::error::Error;
use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::ExecutionLimits;

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Reject, Snapshot, Units};

use riskrt_crypto::approval::{TerminalEvidence, TerminalOutcome};

use riskrt_crypto::registry::RegistryError;

use riskrt_pauli::{ReviewContext, ReviewPurpose};

use riskrt_pauli::stateful::{StatefulError, StatefulReviewer};

const NOW: u64 = 1_000;

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const UNITS: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

fn usd(cents: u128) -> String {
    format!("${}.{:02}", cents / 100, cents % 100,)
}

fn build_intent(number: u64) -> Result<OrderIntent, Box<dyn Error>> {
    let instrument_id = InstrumentId::new("CRYPTO:SPOT:BTC:USD")?;

    let instrument = InstrumentSpec::new(
        instrument_id.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2)?,
        Quantity::new(1)?,
    )?;

    let identity = ExecutionIdentity::new(&format!("proposal-{number}"), "spot-leg", PORTFOLIO)?;

    let order = NewOrder::new(
        ClientOrderId::new(format!("order-{number}"))?,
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

fn build_policy() -> Policy {
    Policy {
        enabled: true,

        version: 1,

        portfolio_id: PORTFOLIO.to_owned(),

        max_age_seconds: 10,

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

                mark_observed_at: NOW,
            },
        )]),
    }
}

fn context(proposal: &str) -> ReviewContext<'_> {
    ReviewContext {
        purpose: ReviewPurpose::StandaloneSpot,

        proposal_id: proposal,

        leg_id: "spot-leg",

        valid_until: NOW + 60,

        approval_ttl_seconds: 30,
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("riskrt -> Pauli stateful offline demonstration");

    println!("=============================================");

    let policy = build_policy();

    let original_snapshot = build_snapshot();

    let first_intent = build_intent(1)?;

    let second_intent = build_intent(2)?;

    let first_approval_id = ClientOrderId::new("approval-1")?;

    let second_approval_id = ClientOrderId::new("approval-2")?;

    let mut reviewer = StatefulReviewer::new(PORTFOLIO, 32)?;

    let execution_limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(900).unwrap(),
        2,
    )?;

    println!();

    println!("Initial portfolio:");

    println!("  Snapshot version: {}", original_snapshot.version);

    println!(
        "  Available USD: {}",
        usd(original_snapshot.available_usd_cents)
    );

    // --------------------------------------------------------
    // 1. Reserve risk capacity.
    // --------------------------------------------------------

    let record = reviewer.reserve(
        &policy,
        &original_snapshot,
        context("proposal-1"),
        &first_intent,
        first_approval_id.clone(),
        NOW,
    )?;

    println!();

    println!("Risk reservation: PASSED");

    println!("  Approval ID: {}", record.approval_id());

    println!("  State: {:?}", record.state());

    println!(
        "  Reserved USD: {}",
        usd(record.reservation().reserved_usd_cents())
    );

    println!(
        "  Projected exposure: {}",
        usd(record.reservation().projected_gross_cents())
    );

    println!("  Expires at: {}", record.expires_at());

    // --------------------------------------------------------
    // 2. Prove that another order cannot reserve the same cash.
    // --------------------------------------------------------

    let concurrent = reviewer.reserve(
        &policy,
        &original_snapshot,
        context("proposal-2"),
        &second_intent,
        second_approval_id.clone(),
        NOW,
    );

    assert!(matches!(
        concurrent,
        Err(StatefulError::Registry(RegistryError::PortfolioBusy))
    ));

    println!();

    println!("Concurrent reservation rejection: PASSED");

    // --------------------------------------------------------
    // 3. Prepare and consume the original approval.
    // --------------------------------------------------------

    let prepared = reviewer.prepare_and_consume(
        &first_approval_id,
        &first_intent,
        &policy,
        &original_snapshot,
        &execution_limits,
        NOW + 1,
    )?;

    println!();

    println!("Pauli execution preparation: PASSED");

    println!(
        "  Prepared notional: {}",
        usd(u128::from(prepared.notional_quote_atoms()))
    );

    println!(
        "  Registry state: {:?}",
        reviewer.registry().active().unwrap().state()
    );

    // --------------------------------------------------------
    // 4. Prove single-use approval consumption.
    // --------------------------------------------------------

    let duplicate = reviewer.prepare_and_consume(
        &first_approval_id,
        &first_intent,
        &policy,
        &original_snapshot,
        &execution_limits,
        NOW + 1,
    );

    assert!(matches!(
        duplicate,
        Err(StatefulError::Registry(RegistryError::InvalidTransition))
    ));

    println!("Duplicate consumption rejection: PASSED");

    // --------------------------------------------------------
    // 5. Establish a synthetic reconciled fill.
    //
    // The hypothetical order costs $9.00 plus $0.09
    // in assumed fees. This is not an actual venue fill.
    // --------------------------------------------------------

    let mut reconciled_snapshot = original_snapshot.clone();

    reconciled_snapshot.version = 2;

    reconciled_snapshot.observed_at = NOW + 3;

    reconciled_snapshot.available_usd_cents = 91;

    let btc = reconciled_snapshot
        .assets
        .get_mut(&Asset::Btc)
        .expect("BTC fixture exists");

    btc.position_lots = 10_000;

    btc.available_lots = 10_000;

    btc.mark_observed_at = NOW + 3;

    reviewer.reconcile(
        &first_approval_id,
        TerminalEvidence {
            client_order_id: record.client_order_id(),

            fingerprint: record.fingerprint(),

            outcome: TerminalOutcome::Filled,

            terminal_at: NOW + 2,
        },
        &reconciled_snapshot,
        NOW + 3,
    )?;

    println!();

    println!("Synthetic terminal reconciliation: PASSED");

    println!("  Snapshot version: {}", reconciled_snapshot.version);

    println!(
        "  Remaining USD: {}",
        usd(reconciled_snapshot.available_usd_cents)
    );

    println!(
        "  BTC inventory: {} lots",
        reconciled_snapshot.assets[&Asset::Btc].position_lots
    );

    println!("  Reservation released: {}", !reviewer.registry().is_busy());

    // --------------------------------------------------------
    // 6. Reject reuse of the original pre-fill snapshot.
    // --------------------------------------------------------

    let stale = reviewer.reserve(
        &policy,
        &original_snapshot,
        context("proposal-2"),
        &second_intent,
        second_approval_id.clone(),
        NOW + 3,
    );

    assert!(matches!(
        stale,
        Err(StatefulError::Registry(
            RegistryError::SnapshotVersionRegressed
        ))
    ));

    println!("Old snapshot reuse rejection: PASSED");

    // --------------------------------------------------------
    // 7. Assess the second order against updated balances.
    // --------------------------------------------------------

    let insufficient_cash = reviewer.reserve(
        &policy,
        &reconciled_snapshot,
        context("proposal-2"),
        &second_intent,
        second_approval_id,
        NOW + 3,
    );

    assert!(matches!(
        insufficient_cash,
        Err(StatefulError::Registry(RegistryError::RiskRejected(
            Reject::InsufficientUsd
        )))
    ));

    println!("Insufficient remaining cash rejection: PASSED");

    println!();

    println!("Final registry:");

    println!("  Historical approvals: {}", reviewer.registry().len());

    println!("  Active reservation: {}", reviewer.registry().is_busy());

    println!(
        "  Latest snapshot version: {:?}",
        reviewer.registry().last_snapshot_version()
    );

    println!();

    println!("Stateful offline integration complete.");

    println!("No Coinbase order was transmitted.");

    Ok(())
}

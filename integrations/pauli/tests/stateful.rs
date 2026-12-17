use std::collections::BTreeMap;
use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;

use pauli_intent::preparation::ExecutionLimits;

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Reject, Snapshot, Units};

use riskrt_crypto::approval::{ApprovalRecord, ApprovalState, TerminalEvidence, TerminalOutcome};

use riskrt_crypto::registry::RegistryError;

use riskrt_pauli::{ReviewContext, ReviewError, ReviewPurpose};

use riskrt_pauli::stateful::{StatefulError, StatefulReviewer};

const NOW: u64 = 1_000;

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const UNITS: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

fn approval_id(number: u64) -> ClientOrderId {
    ClientOrderId::new(format!("approval-{number}")).unwrap()
}

fn make_intent(number: u64, lots: u64, side: Side) -> OrderIntent {
    let instrument_id = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

    let instrument = InstrumentSpec::new(
        instrument_id.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    let identity =
        ExecutionIdentity::new(&format!("proposal-{number}"), "spot-leg", PORTFOLIO).unwrap();

    let order = NewOrder::new(
        ClientOrderId::new(format!("order-{number}")).unwrap(),
        instrument_id,
        side,
        Quantity::new(lots).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    );

    OrderIntent::new(identity, order, instrument, true).unwrap()
}

fn fixture() -> (Policy, Snapshot) {
    let policy = Policy {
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
    };

    let snapshot = Snapshot {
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
    };

    (policy, snapshot)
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

fn reviewer() -> StatefulReviewer {
    StatefulReviewer::new(PORTFOLIO, 32).unwrap()
}

fn limits(max_cents: u64) -> ExecutionLimits {
    ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(max_cents).unwrap(),
        2,
    )
    .unwrap()
}

fn reserve(
    reviewer: &mut StatefulReviewer,
    policy: &Policy,
    snapshot: &Snapshot,
    intent: &OrderIntent,
    number: u64,
    now: u64,
) -> Result<ApprovalRecord, StatefulError> {
    let proposal = format!("proposal-{number}");

    reviewer.reserve(
        policy,
        snapshot,
        context(&proposal),
        intent,
        approval_id(number),
        now,
    )
}

#[test]
fn reserves_exact_pauli_intent() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    let record = reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    assert_eq!(record.state(), ApprovalState::Reserved);

    assert_eq!(
        record.fingerprint(),
        intent.fingerprint().to_string().as_str()
    );

    assert_eq!(record.client_order_id(), "order-1");

    assert_eq!(record.reservation().reserved_usd_cents(), 909);

    assert_eq!(record.reservation().pending_buy_lots(), 10_000);

    assert!(reviewer.registry().is_busy());
}

#[test]
fn prepares_and_consumes_exactly_once() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    let prepared = reviewer
        .prepare_and_consume(
            &approval_id(1),
            &intent,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        )
        .unwrap();

    assert_eq!(prepared.notional_quote_atoms(), 900);

    assert_eq!(prepared.quote_scale(), 2);

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Consumed { at: NOW + 1 }
    );

    let result = reviewer.prepare_and_consume(
        &approval_id(1),
        &intent,
        &policy,
        &snapshot,
        &limits(900),
        NOW + 1,
    );

    assert!(matches!(
        result,
        Err(StatefulError::Registry(RegistryError::InvalidTransition))
    ));

    assert!(reviewer.registry().is_busy());
}

#[test]
fn rejects_modified_intent_before_consumption() {
    let (policy, snapshot) = fixture();

    let original = make_intent(1, 10_000, Side::Buy);

    let modified = make_intent(1, 9_999, Side::Buy);

    let mut reviewer = reviewer();

    reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW).unwrap();

    let result = reviewer.prepare_and_consume(
        &approval_id(1),
        &modified,
        &policy,
        &snapshot,
        &limits(900),
        NOW + 1,
    );

    assert!(matches!(
        result,
        Err(StatefulError::Registry(RegistryError::FingerprintMismatch))
    ));

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );
}

#[test]
fn pauli_rejection_does_not_consume_reservation() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    let result = reviewer.prepare_and_consume(
        &approval_id(1),
        &intent,
        &policy,
        &snapshot,
        &limits(899),
        NOW + 1,
    );

    assert!(matches!(result, Err(StatefulError::Pauli(_))));

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );

    assert_eq!(
        reviewer
            .registry()
            .active_reservation()
            .unwrap()
            .reserved_usd_cents(),
        909
    );
}

#[test]
fn prevents_second_reservation_for_same_portfolio() {
    let (policy, snapshot) = fixture();

    let first = make_intent(1, 10_000, Side::Buy);

    let second = make_intent(2, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    reserve(&mut reviewer, &policy, &snapshot, &first, 1, NOW).unwrap();

    let result = reserve(&mut reviewer, &policy, &snapshot, &second, 2, NOW);

    assert!(matches!(
        result,
        Err(StatefulError::Registry(RegistryError::PortfolioBusy))
    ));

    reviewer
        .cancel_unconsumed(&approval_id(1), NOW + 1)
        .unwrap();

    reserve(&mut reviewer, &policy, &snapshot, &second, 2, NOW + 1).unwrap();

    assert_eq!(reviewer.registry().len(), 2);
}

#[test]
fn proposal_deadline_limits_stateful_expiry() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    let record = reviewer
        .reserve(
            &policy,
            &snapshot,
            ReviewContext {
                valid_until: NOW + 2,
                ..context("proposal-1")
            },
            &intent,
            approval_id(1),
            NOW,
        )
        .unwrap();

    assert_eq!(record.expires_at(), NOW + 2);

    let result = reviewer.prepare_and_consume(
        &approval_id(1),
        &intent,
        &policy,
        &snapshot,
        &limits(900),
        NOW + 2,
    );

    assert!(matches!(
        result,
        Err(StatefulError::Registry(RegistryError::ApprovalExpired))
    ));

    reviewer
        .expire_unconsumed(&approval_id(1), NOW + 2)
        .unwrap();

    assert!(!reviewer.registry().is_busy());
}

#[test]
fn rejects_preparation_after_policy_change() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    let mut changed_policy = policy.clone();

    changed_policy.enabled = false;

    changed_policy.version += 1;

    let result = reviewer.prepare_and_consume(
        &approval_id(1),
        &intent,
        &changed_policy,
        &snapshot,
        &limits(900),
        NOW + 1,
    );

    assert!(matches!(
        result,
        Err(StatefulError::Registry(RegistryError::EvidenceChanged))
    ));

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );
}

#[test]
fn rejects_multi_leg_context() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    let result = reviewer.reserve(
        &policy,
        &snapshot,
        ReviewContext {
            purpose: ReviewPurpose::MultiLeg,
            ..context("proposal-1")
        },
        &intent,
        approval_id(1),
        NOW,
    );

    assert!(matches!(
        result,
        Err(StatefulError::Review(ReviewError::UnsupportedPurpose))
    ));

    assert!(reviewer.registry().is_empty());
}

#[test]
fn consumed_reservation_survives_expiry() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    let record = reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    reviewer
        .prepare_and_consume(
            &approval_id(1),
            &intent,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        )
        .unwrap();

    let after_expiry = record.expires_at() + 1;

    assert!(matches!(
        reviewer.expire_unconsumed(&approval_id(1), after_expiry,),
        Err(StatefulError::Registry(RegistryError::InvalidTransition))
    ));

    assert!(matches!(
        reviewer.cancel_unconsumed(&approval_id(1), after_expiry,),
        Err(StatefulError::Registry(RegistryError::InvalidTransition))
    ));

    assert!(reviewer.registry().is_busy());

    assert_eq!(
        reviewer
            .registry()
            .active_reservation()
            .unwrap()
            .reserved_usd_cents(),
        909
    );
}

#[test]
fn reconciliation_requires_exact_terminal_evidence() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    let record = reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    reviewer
        .prepare_and_consume(
            &approval_id(1),
            &intent,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        )
        .unwrap();

    let mut refreshed = snapshot.clone();

    refreshed.version += 1;

    refreshed.observed_at = NOW + 3;

    let evidence = TerminalEvidence {
        client_order_id: record.client_order_id(),

        fingerprint: record.fingerprint(),

        outcome: TerminalOutcome::NotSubmitted,

        terminal_at: NOW + 2,
    };

    let wrong_evidence = TerminalEvidence {
        client_order_id: "wrong-order",
        ..evidence
    };

    assert!(matches!(
        reviewer.reconcile(&approval_id(1), wrong_evidence, &refreshed, NOW + 3,),
        Err(StatefulError::Registry(
            RegistryError::InvalidTerminalEvidence
        ))
    ));

    assert!(reviewer.registry().is_busy());

    reviewer
        .reconcile(&approval_id(1), evidence, &refreshed, NOW + 3)
        .unwrap();

    assert!(!reviewer.registry().is_busy());
}

#[test]
fn reconciled_fill_prevents_reuse_of_old_cash_snapshot() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(1, 10_000, Side::Buy);

    let mut reviewer = reviewer();

    let record = reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    reviewer
        .prepare_and_consume(
            &approval_id(1),
            &intent,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        )
        .unwrap();

    // Synthetic reconciled fill:
    // $10.00 starting cash, $9.09 assumed total cost.

    let mut refreshed = snapshot.clone();

    refreshed.version += 1;

    refreshed.observed_at = NOW + 3;

    refreshed.available_usd_cents = 91;

    let btc = refreshed.assets.get_mut(&Asset::Btc).unwrap();

    btc.position_lots = 10_000;

    btc.available_lots = 10_000;

    btc.mark_observed_at = NOW + 3;

    reviewer
        .reconcile(
            &approval_id(1),
            TerminalEvidence {
                client_order_id: record.client_order_id(),

                fingerprint: record.fingerprint(),

                outcome: TerminalOutcome::Filled,

                terminal_at: NOW + 2,
            },
            &refreshed,
            NOW + 3,
        )
        .unwrap();

    assert!(!reviewer.registry().is_busy());

    assert_eq!(reviewer.registry().last_snapshot_version(), Some(2));

    let next = make_intent(2, 10_000, Side::Buy);

    let stale_result = reserve(&mut reviewer, &policy, &snapshot, &next, 2, NOW + 3);

    assert!(matches!(
        stale_result,
        Err(StatefulError::Registry(
            RegistryError::SnapshotVersionRegressed
        ))
    ));

    let current_result = reserve(&mut reviewer, &policy, &refreshed, &next, 2, NOW + 3);

    assert!(matches!(
        current_result,
        Err(StatefulError::Registry(RegistryError::RiskRejected(
            Reject::InsufficientUsd
        )))
    ));

    assert!(!reviewer.registry().is_busy());
}

#[test]
fn sell_order_reserves_settled_inventory() {
    let (policy, mut snapshot) = fixture();

    snapshot.available_usd_cents = 0;

    let btc = snapshot.assets.get_mut(&Asset::Btc).unwrap();

    btc.position_lots = 10_000;

    btc.available_lots = 10_000;

    let intent = make_intent(1, 10_000, Side::Sell);

    let mut reviewer = reviewer();

    let record = reserve(&mut reviewer, &policy, &snapshot, &intent, 1, NOW).unwrap();

    assert_eq!(record.reservation().reserved_sell_lots(), 10_000);

    assert_eq!(record.reservation().reserved_usd_cents(), 0);

    let prepared = reviewer
        .prepare_and_consume(
            &approval_id(1),
            &intent,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        )
        .unwrap();

    assert_eq!(prepared.notional_quote_atoms(), 900);
}

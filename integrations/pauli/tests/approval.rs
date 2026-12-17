use std::collections::BTreeMap;
use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side as PauliSide,
    TimeInForce,
};

use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::{ExecutionLimits, prepare_order};

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Reject, Snapshot, Units};

use riskrt_pauli::{
    OfflineApproval, ReviewContext, ReviewError, ReviewPurpose, normalize_intent, review_offline,
};

const NOW: u64 = 1_000;

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const OTHER_PORTFOLIO: &str = "22222222-2222-2222-2222-222222222222";

const PROPOSAL: &str = "riskrt-demo-proposal-1";
const LEG: &str = "spot-leg";

const UNITS: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

#[derive(Debug, Clone, Copy)]
struct IntentInput {
    base: &'static str,
    portfolio: &'static str,
    proposal: &'static str,
    leg: &'static str,
    client_order_id: &'static str,
    side: PauliSide,
    lots: u64,
    price_ticks: u64,
    quantity_scale: u32,
    post_only: bool,
    time_in_force: TimeInForce,
}

impl Default for IntentInput {
    fn default() -> Self {
        Self {
            base: "BTC",
            portfolio: PORTFOLIO,
            proposal: PROPOSAL,
            leg: LEG,
            client_order_id: "riskrt-demo-order-1",
            side: PauliSide::Buy,
            lots: 10_000,
            price_ticks: 9_000_000,
            quantity_scale: 8,
            post_only: true,
            time_in_force: TimeInForce::GoodTillCancelled,
        }
    }
}

/// Construct a real immutable Pauli OrderIntent.
///
/// The fingerprint is calculated by Pauli, never by riskrt.
fn make_intent(input: IntentInput) -> OrderIntent {
    let instrument_id = InstrumentId::new(format!("CRYPTO:SPOT:{}:USD", input.base)).unwrap();

    let instrument = InstrumentSpec::new(
        instrument_id.clone(),
        format!("{}-USD", input.base),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), input.quantity_scale).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    let identity = ExecutionIdentity::new(input.proposal, input.leg, input.portfolio).unwrap();

    let order = NewOrder::new(
        ClientOrderId::new(input.client_order_id).unwrap(),
        instrument_id,
        input.side,
        Quantity::new(input.lots).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(input.price_ticks).unwrap(),
        },
        input.time_in_force,
    );

    OrderIntent::new(identity, order, instrument, input.post_only).unwrap()
}

/// Independently configured risk policy and reconciled
/// portfolio evidence.
fn fixture() -> (Policy, Snapshot) {
    let policy = Policy {
        enabled: true,
        version: 7,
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
    };

    let snapshot = Snapshot {
        version: 42,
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
    };

    (policy, snapshot)
}

fn context() -> ReviewContext<'static> {
    ReviewContext {
        purpose: ReviewPurpose::StandaloneSpot,
        proposal_id: PROPOSAL,
        leg_id: LEG,
        valid_until: NOW + 60,
        approval_ttl_seconds: 30,
    }
}

fn evaluate(
    policy: &Policy,
    snapshot: &Snapshot,
    review_context: ReviewContext<'_>,
    intent: &OrderIntent,
    now: u64,
) -> Result<OfflineApproval, ReviewError> {
    review_offline(
        policy,
        snapshot,
        review_context,
        intent,
        ClientOrderId::new("riskrt-approval-1").unwrap(),
        now,
    )
}

#[test]
fn normalizes_exact_pauli_order_fields() {
    let intent = make_intent(IntentInput::default());

    let normalized = normalize_intent(&intent).unwrap();

    assert_eq!(normalized.portfolio_id, PORTFOLIO);
    assert_eq!(normalized.asset, Asset::Btc);
    assert_eq!(normalized.side, riskrt_crypto::Side::Buy);
    assert_eq!(normalized.units, UNITS);
    assert_eq!(normalized.lots, 10_000);
    assert_eq!(normalized.limit_ticks, 9_000_000);
}

#[test]
fn issues_approval_for_successful_risk_assessment() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let approved = evaluate(&policy, &snapshot, context(), &intent, NOW).unwrap();

    let result = approved.assessment();

    assert_eq!(result.policy_version, 7);
    assert_eq!(result.snapshot_version, 42);
    assert_eq!(result.limit_notional_cents, 900);
    assert_eq!(result.conservative_order_cents, 900);
    assert_eq!(result.required_usd_cents, 909);
    assert_eq!(result.projected_position_lots, 10_000);
    assert_eq!(result.projected_position_cents, 900);
    assert_eq!(result.projected_gross_cents, 900);

    assert!(approved.approval().validate(&intent, NOW).is_ok());
}

#[test]
fn successful_approval_prepares_pauli_order() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let approved = evaluate(&policy, &snapshot, context(), &intent, NOW).unwrap();

    let limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(900).unwrap(),
        2,
    )
    .unwrap();

    let prepared = prepare_order(&intent, approved.approval(), &limits, NOW).unwrap();

    assert_eq!(prepared.notional_quote_atoms(), 900);
    assert_eq!(prepared.quote_scale(), 2);
}

#[test]
fn approval_does_not_bypass_pauli_execution_limits() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let approved = evaluate(&policy, &snapshot, context(), &intent, NOW).unwrap();

    let stricter_limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(899).unwrap(),
        2,
    )
    .unwrap();

    assert!(prepare_order(&intent, approved.approval(), &stricter_limits, NOW,).is_err());
}

#[test]
fn rejects_order_above_quantity_limit() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput {
        lots: 10_001,
        ..IntentInput::default()
    });

    let result = evaluate(&policy, &snapshot, context(), &intent, NOW);

    assert!(matches!(
        result,
        Err(ReviewError::RiskRejected(Reject::QuantityLimit))
    ));
}

#[test]
fn rejects_insufficient_cash() {
    let (policy, mut snapshot) = fixture();

    snapshot.available_usd_cents = 908;

    let intent = make_intent(IntentInput::default());

    let result = evaluate(&policy, &snapshot, context(), &intent, NOW);

    assert!(matches!(
        result,
        Err(ReviewError::RiskRejected(Reject::InsufficientUsd))
    ));
}

#[test]
fn rejects_unreconciled_portfolio() {
    let (policy, mut snapshot) = fixture();

    snapshot.complete_and_idle = false;

    let intent = make_intent(IntentInput::default());

    let result = evaluate(&policy, &snapshot, context(), &intent, NOW);

    assert!(matches!(
        result,
        Err(ReviewError::RiskRejected(Reject::UnreconciledOrBusy))
    ));
}

#[test]
fn rejects_stale_risk_evidence() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let result = evaluate(&policy, &snapshot, context(), &intent, NOW + 5);

    assert!(matches!(
        result,
        Err(ReviewError::RiskRejected(Reject::StaleEvidence))
    ));
}

#[test]
fn rejects_instrument_units_mismatch() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput {
        quantity_scale: 7,
        ..IntentInput::default()
    });

    let result = evaluate(&policy, &snapshot, context(), &intent, NOW);

    assert!(matches!(
        result,
        Err(ReviewError::RiskRejected(Reject::UnitsMismatch))
    ));
}

#[test]
fn rejects_wrong_portfolio() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput {
        portfolio: OTHER_PORTFOLIO,
        ..IntentInput::default()
    });

    let result = evaluate(&policy, &snapshot, context(), &intent, NOW);

    assert!(matches!(
        result,
        Err(ReviewError::RiskRejected(Reject::WrongPortfolio))
    ));
}

#[test]
fn rejects_wrong_proposal_or_leg() {
    let (policy, snapshot) = fixture();

    for input in [
        IntentInput {
            proposal: "different-proposal",
            ..IntentInput::default()
        },
        IntentInput {
            leg: "different-leg",
            ..IntentInput::default()
        },
    ] {
        let intent = make_intent(input);

        let result = evaluate(&policy, &snapshot, context(), &intent, NOW);

        assert!(matches!(result, Err(ReviewError::WrongIntentIdentity)));
    }
}

#[test]
fn rejects_multi_leg_review_context() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let review_context = ReviewContext {
        purpose: ReviewPurpose::MultiLeg,
        ..context()
    };

    let result = evaluate(&policy, &snapshot, review_context, &intent, NOW);

    assert!(matches!(result, Err(ReviewError::UnsupportedPurpose)));
}

#[test]
fn rejects_unsupported_product() {
    let intent = make_intent(IntentInput {
        base: "DOGE",
        ..IntentInput::default()
    });

    assert!(matches!(
        normalize_intent(&intent),
        Err(ReviewError::UnsupportedProduct)
    ));
}

#[test]
fn rejects_unsupported_order_instructions() {
    let inputs = [
        IntentInput {
            post_only: false,
            ..IntentInput::default()
        },
        IntentInput {
            time_in_force: TimeInForce::ImmediateOrCancel,
            ..IntentInput::default()
        },
    ];

    for input in inputs {
        let intent = make_intent(input);

        assert!(matches!(
            normalize_intent(&intent),
            Err(ReviewError::UnsupportedInstruction)
        ));
    }
}

#[test]
fn approval_expires_with_risk_evidence() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let approved = evaluate(&policy, &snapshot, context(), &intent, NOW).unwrap();

    assert_eq!(approved.expires_at(), NOW + 5);

    assert!(approved.approval().validate(&intent, NOW + 4).is_ok());

    assert!(approved.approval().validate(&intent, NOW + 5).is_err());
}

#[test]
fn approval_expiry_respects_proposal_and_requested_ttl() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let proposal_limited = evaluate(
        &policy,
        &snapshot,
        ReviewContext {
            valid_until: NOW + 1,
            ..context()
        },
        &intent,
        NOW,
    )
    .unwrap();

    assert_eq!(proposal_limited.expires_at(), NOW + 1);

    let ttl_limited = evaluate(
        &policy,
        &snapshot,
        ReviewContext {
            approval_ttl_seconds: 2,
            ..context()
        },
        &intent,
        NOW,
    )
    .unwrap();

    assert_eq!(ttl_limited.expires_at(), NOW + 2);
}

#[test]
fn rejects_expired_proposal() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    let result = evaluate(
        &policy,
        &snapshot,
        ReviewContext {
            valid_until: NOW,
            ..context()
        },
        &intent,
        NOW,
    );

    assert!(matches!(result, Err(ReviewError::ExpiredProposal)));
}

#[test]
fn rejects_invalid_approval_ttl() {
    let (policy, snapshot) = fixture();

    let intent = make_intent(IntentInput::default());

    for ttl in [0, 301] {
        let result = evaluate(
            &policy,
            &snapshot,
            ReviewContext {
                approval_ttl_seconds: ttl,
                ..context()
            },
            &intent,
            NOW,
        );

        assert!(matches!(result, Err(ReviewError::InvalidApprovalLifetime)));
    }
}

#[test]
fn rejects_fingerprint_changes_after_approval() {
    let (policy, snapshot) = fixture();

    let original = make_intent(IntentInput::default());

    let approved = evaluate(&policy, &snapshot, context(), &original, NOW).unwrap();

    let mutations = [
        IntentInput {
            lots: 9_999,
            ..IntentInput::default()
        },
        IntentInput {
            price_ticks: 8_999_999,
            ..IntentInput::default()
        },
        IntentInput {
            side: PauliSide::Sell,
            ..IntentInput::default()
        },
        IntentInput {
            client_order_id: "different-order",
            ..IntentInput::default()
        },
        IntentInput {
            proposal: "different-proposal",
            ..IntentInput::default()
        },
        IntentInput {
            leg: "different-leg",
            ..IntentInput::default()
        },
        IntentInput {
            portfolio: OTHER_PORTFOLIO,
            ..IntentInput::default()
        },
        IntentInput {
            quantity_scale: 7,
            ..IntentInput::default()
        },
        IntentInput {
            post_only: false,
            ..IntentInput::default()
        },
    ];

    for input in mutations {
        let changed = make_intent(input);

        assert_ne!(original.fingerprint(), changed.fingerprint());

        assert!(approved.approval().validate(&changed, NOW).is_err());
    }

    assert!(approved.approval().validate(&original, NOW).is_ok());
}

#[allow(dead_code)]
#[path = "../fixtures/mod.rs"]
mod fixtures;

use pauli_core::{NewOrder, OrderKind, Side, TimeInForce};
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use riskrt_crypto::approval::ApprovalState;
use riskrt_pauli::durable::{
    DurableReviewer,
    ioc_fixture::{IOC_FIXTURE_PORTFOLIO, normalize_ioc_fixture},
};
use riskrt_pauli::{ReviewContext, ReviewPurpose, normalize_intent};

fn ioc(
    portfolio: &str,
    side: Side,
    kind: OrderKind,
    tif: TimeInForce,
    post_only: bool,
) -> OrderIntent {
    let old = fixtures::intent(1, 10_000);
    let intent = ExecutionIdentity::new("proposal-1", "spot-leg", portfolio).unwrap();
    let order = NewOrder::new(
        old.order().client_order_id().clone(),
        old.instrument().id().clone(),
        side,
        old.order().quantity(),
        kind,
        tif,
    );
    OrderIntent::new(intent, order, old.instrument().clone(), post_only).unwrap()
}

#[test]
fn strict_fixture_instruction_and_legacy_isolation() {
    let kind = fixtures::intent(1, 10_000).order().kind();
    let valid = ioc(
        IOC_FIXTURE_PORTFOLIO,
        Side::Buy,
        kind,
        TimeInForce::ImmediateOrCancel,
        false,
    );
    assert!(normalize_ioc_fixture(&valid).is_ok());
    assert!(normalize_intent(&valid).is_err());
    for bad in [
        ioc(
            fixtures::PORTFOLIO,
            Side::Buy,
            kind,
            TimeInForce::ImmediateOrCancel,
            false,
        ),
        ioc(
            IOC_FIXTURE_PORTFOLIO,
            Side::Sell,
            kind,
            TimeInForce::ImmediateOrCancel,
            false,
        ),
        ioc(
            IOC_FIXTURE_PORTFOLIO,
            Side::Buy,
            kind,
            TimeInForce::GoodTillCancelled,
            false,
        ),
        ioc(
            IOC_FIXTURE_PORTFOLIO,
            Side::Buy,
            kind,
            TimeInForce::ImmediateOrCancel,
            true,
        ),
        ioc(
            IOC_FIXTURE_PORTFOLIO,
            Side::Buy,
            OrderKind::Market,
            TimeInForce::ImmediateOrCancel,
            false,
        ),
    ] {
        assert!(normalize_ioc_fixture(&bad).is_err());
    }
}

#[test]
fn durable_fixture_consumption_is_single_use_and_returns_no_payload() {
    let temporary = fixtures::TempJournal::new();
    let path = temporary.path();
    let (mut policy, mut snapshot) = fixtures::fixture();
    policy.portfolio_id = IOC_FIXTURE_PORTFOLIO.into();
    snapshot.portfolio_id = IOC_FIXTURE_PORTFOLIO.into();
    let original = ioc(
        IOC_FIXTURE_PORTFOLIO,
        Side::Buy,
        fixtures::intent(1, 10_000).order().kind(),
        TimeInForce::ImmediateOrCancel,
        false,
    );
    let context = ReviewContext {
        purpose: ReviewPurpose::StandaloneSpot,
        proposal_id: "proposal-1",
        leg_id: "spot-leg",
        valid_until: fixtures::NOW + 3,
        approval_ttl_seconds: 3,
    };
    let approval = fixtures::approval_id(1);
    let mut reviewer = DurableReviewer::create(&path, IOC_FIXTURE_PORTFOLIO, 16).unwrap();
    assert!(
        reviewer
            .reserve(
                &policy,
                &snapshot,
                context,
                &original,
                approval.clone(),
                fixtures::NOW
            )
            .is_err()
    );
    assert_eq!(reviewer.last_sequence(), 1);
    let receipt = reviewer
        .reserve_ioc_fixture(
            &policy,
            &snapshot,
            context,
            &original,
            approval.clone(),
            fixtures::NOW,
        )
        .unwrap();
    assert_eq!(receipt.record.reservation().reserved_usd_cents(), 909);
    assert_eq!(receipt.sequence, 2);
    drop(reviewer);

    let mut reviewer = DurableReviewer::recover(&path, IOC_FIXTURE_PORTFOLIO).unwrap();
    assert!(
        reviewer
            .prepare_and_consume(
                &approval,
                &original,
                &policy,
                &snapshot,
                &fixtures::limits(900),
                fixtures::NOW + 1
            )
            .is_err()
    );
    assert_eq!(reviewer.last_sequence(), 2);
    let mut changed = snapshot.clone();
    changed.version += 1;
    assert!(
        reviewer
            .consume_ioc_fixture(&approval, &original, &policy, &changed, fixtures::NOW + 1)
            .is_err()
    );
    assert_eq!(reviewer.last_sequence(), 2);
    assert!(
        reviewer
            .consume_ioc_fixture(&approval, &original, &policy, &snapshot, fixtures::NOW + 3)
            .is_err()
    );
    assert_eq!(reviewer.last_sequence(), 2);
    assert_eq!(
        reviewer
            .consume_ioc_fixture(&approval, &original, &policy, &snapshot, fixtures::NOW + 1)
            .unwrap(),
        3
    );
    drop(reviewer);

    let mut reviewer = DurableReviewer::recover(&path, IOC_FIXTURE_PORTFOLIO).unwrap();
    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Consumed {
            at: fixtures::NOW + 1
        }
    );
    assert!(
        reviewer
            .consume_ioc_fixture(&approval, &original, &policy, &snapshot, fixtures::NOW + 1)
            .is_err()
    );
    assert_eq!(reviewer.last_sequence(), 3);
    assert_eq!(
        reviewer
            .registry()
            .active_reservation()
            .unwrap()
            .reserved_usd_cents(),
        909
    );
}

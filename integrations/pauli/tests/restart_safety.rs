#[path = "../fixtures/mod.rs"]
mod fixtures;

use std::fmt::Debug;
use std::fs;

use fixtures::{
    NOW, PORTFOLIO, TempJournal, approval_id, context,
    filled_evidence, filled_snapshot, fixture, intent,
    limits, reserve,
};

use riskrt_crypto::approval::{
    ApprovalState, TerminalOutcome,
};

use riskrt_crypto::event::EventError;

use riskrt_crypto::registry::RegistryError;

use riskrt_crypto::replay::{
    ReplayError, inspect_journal,
};

use riskrt_pauli::durable::{
    DurableError, DurableReviewer,
};

fn assert_registry_rejection<T: Debug>(
    result: Result<T, DurableError>,
    expected: RegistryError,
) {
    match result.expect_err("operation must be rejected") {
        DurableError::Persistence(
            ReplayError::Event(
                EventError::Registry(actual),
            ),
        ) => {
            assert_eq!(actual, expected);
        }

        other => {
            panic!("unexpected rejection: {other:?}");
        }
    }
}

#[test]
fn cancelled_approval_remains_a_duplicate_tombstone_after_restart() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    {
        let mut reviewer =
            DurableReviewer::create(&path, PORTFOLIO, 32)
                .unwrap();

        reserve(
            &mut reviewer,
            &policy,
            &snapshot,
            &original,
            1,
            NOW,
        )
        .unwrap();

        let sequence = reviewer
            .cancel_unconsumed(&approval_id(1), NOW + 1)
            .unwrap();

        assert_eq!(sequence, 3);
    }

    let before = fs::read(&path).unwrap();

    let mut reviewer =
        DurableReviewer::recover(&path, PORTFOLIO)
            .unwrap();

    assert!(!reviewer.registry().is_busy());

    assert_eq!(
        reviewer.registry().get("approval-1").unwrap().state(),
        ApprovalState::CancelledBeforeConsume {
            at: NOW + 1
        }
    );

    let second = intent(2, 10_000);

    // A different order cannot reuse an old approval ID.

    assert_registry_rejection(
        reviewer.reserve(
            &policy,
            &snapshot,
            context("proposal-2"),
            &second,
            approval_id(1),
            NOW + 2,
        ),
        RegistryError::DuplicateApprovalId,
    );

    // A different approval cannot reuse an old client order ID.

    assert_registry_rejection(
        reviewer.reserve(
            &policy,
            &snapshot,
            context("proposal-1"),
            &original,
            approval_id(2),
            NOW + 2,
        ),
        RegistryError::DuplicateClientOrderId,
    );

    assert_eq!(reviewer.last_sequence(), 3);

    assert_eq!(reviewer.registry().len(), 1);

    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn consumed_approval_cannot_be_released_by_expiry_or_cancellation() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let expiry;

    {
        let mut reviewer =
            DurableReviewer::create(&path, PORTFOLIO, 32)
                .unwrap();

        let reservation = reserve(
            &mut reviewer,
            &policy,
            &snapshot,
            &original,
            1,
            NOW,
        )
        .unwrap();

        expiry = reservation.record.expires_at();

        reviewer
            .prepare_and_consume(
                &approval_id(1),
                &original,
                &policy,
                &snapshot,
                &limits(900),
                NOW + 1,
            )
            .unwrap();
    }

    let before = fs::read(&path).unwrap();

    let mut reviewer =
        DurableReviewer::recover(&path, PORTFOLIO)
            .unwrap();

    assert_registry_rejection(
        reviewer.cancel_unconsumed(
            &approval_id(1),
            expiry,
        ),
        RegistryError::InvalidTransition,
    );

    assert_registry_rejection(
        reviewer.expire_unconsumed(
            &approval_id(1),
            expiry,
        ),
        RegistryError::InvalidTransition,
    );

    let second = intent(2, 10_000);

    assert_registry_rejection(
        reserve(
            &mut reviewer,
            &policy,
            &snapshot,
            &second,
            2,
            expiry,
        ),
        RegistryError::PortfolioBusy,
    );

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Consumed { at: NOW + 1 }
    );

    assert_eq!(
        reviewer
            .registry()
            .active_reservation()
            .unwrap()
            .reserved_usd_cents(),
        909
    );

    assert!(reviewer.registry().is_busy());

    assert_eq!(reviewer.last_sequence(), 3);

    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn invalid_terminal_evidence_never_releases_reserved_cash() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let refreshed = filled_snapshot(&snapshot);

    let record;

    {
        let mut reviewer =
            DurableReviewer::create(&path, PORTFOLIO, 32)
                .unwrap();

        let receipt = reserve(
            &mut reviewer,
            &policy,
            &snapshot,
            &original,
            1,
            NOW,
        )
        .unwrap();

        record = receipt.record;

        reviewer
            .prepare_and_consume(
                &approval_id(1),
                &original,
                &policy,
                &snapshot,
                &limits(900),
                NOW + 1,
            )
            .unwrap();
    }

    let before = fs::read(&path).unwrap();

    {
        let mut reviewer =
            DurableReviewer::recover(&path, PORTFOLIO)
                .unwrap();

        let mut wrong_order = filled_evidence(&record);

        wrong_order.client_order_id =
            "different-order".to_owned();

        assert_registry_rejection(
            reviewer.reconcile(
                &approval_id(1),
                wrong_order,
                &refreshed,
                NOW + 3,
            ),
            RegistryError::InvalidTerminalEvidence,
        );

        // The pre-trade snapshot cannot establish the
        // post-trade portfolio.

        assert_registry_rejection(
            reviewer.reconcile(
                &approval_id(1),
                filled_evidence(&record),
                &snapshot,
                NOW + 3,
            ),
            RegistryError::InvalidTerminalEvidence,
        );

        // A snapshot observed at the same time as the terminal
        // event is not sufficiently ordered.

        let mut premature = refreshed.clone();

        premature.observed_at = NOW + 2;

        assert_registry_rejection(
            reviewer.reconcile(
                &approval_id(1),
                filled_evidence(&record),
                &premature,
                NOW + 3,
            ),
            RegistryError::InvalidTerminalEvidence,
        );

        assert!(reviewer.registry().is_busy());

        assert_eq!(reviewer.last_sequence(), 3);

        assert_eq!(fs::read(&path).unwrap(), before);
    }

    {
        let mut reviewer =
            DurableReviewer::recover(&path, PORTFOLIO)
                .unwrap();

        assert!(reviewer.registry().is_busy());

        let sequence = reviewer
            .reconcile(
                &approval_id(1),
                filled_evidence(&record),
                &refreshed,
                NOW + 3,
            )
            .unwrap();

        assert_eq!(sequence, 4);
    }

    let inspection = inspect_journal(&path).unwrap();

    assert_eq!(inspection.last_sequence(), 4);

    assert!(!inspection.registry().is_busy());

    assert_eq!(
        inspection.registry().last_snapshot_version(),
        Some(2)
    );

    assert_eq!(
        inspection.registry().get("approval-1").unwrap().state(),
        ApprovalState::Reconciled {
            at: NOW + 3,
            snapshot_version: 2,
            outcome: TerminalOutcome::Filled,
        }
    );
}

#[test]
fn exhausted_registry_capacity_is_preserved_after_restart() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    {
        let mut reviewer =
            DurableReviewer::create(&path, PORTFOLIO, 1)
                .unwrap();

        reserve(
            &mut reviewer,
            &policy,
            &snapshot,
            &original,
            1,
            NOW,
        )
        .unwrap();

        reviewer
            .cancel_unconsumed(&approval_id(1), NOW + 1)
            .unwrap();
    }

    let before = fs::read(&path).unwrap();

    let mut reviewer =
        DurableReviewer::recover(&path, PORTFOLIO)
            .unwrap();

    assert_eq!(reviewer.registry().capacity(), 1);

    assert_eq!(reviewer.registry().len(), 1);

    assert!(!reviewer.registry().is_busy());

    let second = intent(2, 10_000);

    assert_registry_rejection(
        reserve(
            &mut reviewer,
            &policy,
            &snapshot,
            &second,
            2,
            NOW + 2,
        ),
        RegistryError::RegistryFull,
    );

    assert_eq!(reviewer.last_sequence(), 3);

    assert_eq!(fs::read(&path).unwrap(), before);
}

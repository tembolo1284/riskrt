#[path = "../fixtures/mod.rs"]
mod fixtures;

use std::fs;

use fixtures::{
    NOW, PORTFOLIO, TempJournal, approval_id, filled_evidence, filled_snapshot, fixture, intent,
    limits, reserve,
};

use riskrt_crypto::approval::ApprovalState;

use riskrt_crypto::event::EventError;

use riskrt_crypto::journal::JournalError;

use riskrt_crypto::registry::RegistryError;

use riskrt_crypto::replay::ReplayError;

use riskrt_crypto::Reject;

use riskrt_pauli::durable::{DurableError, DurableReviewer};

#[test]
fn durable_reservation_and_consumption_survive_restart() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    {
        let mut reviewer = DurableReviewer::create(&path, PORTFOLIO, 32).unwrap();

        assert_eq!(reviewer.last_sequence(), 1);

        let reservation = reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW).unwrap();

        assert_eq!(reservation.sequence, 2);
    }

    {
        let mut reviewer = DurableReviewer::recover(&path, PORTFOLIO).unwrap();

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

        let prepared = reviewer
            .prepare_and_consume(
                &approval_id(1),
                &original,
                &policy,
                &snapshot,
                &limits(900),
                NOW + 1,
            )
            .unwrap();

        assert_eq!(prepared.sequence, 3);

        assert_eq!(prepared.prepared.notional_quote_atoms(), 900);
    }

    let mut reviewer = DurableReviewer::recover(&path, PORTFOLIO).unwrap();

    assert_eq!(reviewer.last_sequence(), 3);

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Consumed { at: NOW + 1 }
    );

    assert!(matches!(
        reviewer.prepare_and_consume(
            &approval_id(1),
            &original,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        ),
        Err(DurableError::Registry(RegistryError::InvalidTransition))
    ));

    let second = intent(2, 10_000);

    assert!(matches!(
        reserve(&mut reviewer, &policy, &snapshot, &second, 2, NOW + 2,),
        Err(DurableError::Persistence(ReplayError::Event(
            EventError::Registry(RegistryError::PortfolioBusy)
        )))
    ));

    assert!(reviewer.registry().is_busy());
}

#[test]
fn durable_reconciliation_prevents_old_snapshot_reuse() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let refreshed = filled_snapshot(&snapshot);

    {
        let mut reviewer = DurableReviewer::create(&path, PORTFOLIO, 32).unwrap();

        let reservation = reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW).unwrap();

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

        let sequence = reviewer
            .reconcile(
                &approval_id(1),
                filled_evidence(&reservation.record),
                &refreshed,
                NOW + 3,
            )
            .unwrap();

        assert_eq!(sequence, 4);
    }

    let mut reviewer = DurableReviewer::recover(&path, PORTFOLIO).unwrap();

    assert_eq!(reviewer.last_sequence(), 4);

    assert!(!reviewer.registry().is_busy());

    assert_eq!(reviewer.registry().last_snapshot_version(), Some(2));

    let next = intent(2, 10_000);

    assert!(matches!(
        reserve(&mut reviewer, &policy, &snapshot, &next, 2, NOW + 3,),
        Err(DurableError::Persistence(ReplayError::Event(
            EventError::Registry(RegistryError::SnapshotVersionRegressed)
        )))
    ));

    assert!(matches!(
        reserve(&mut reviewer, &policy, &refreshed, &next, 2, NOW + 3,),
        Err(DurableError::Persistence(ReplayError::Event(
            EventError::Registry(RegistryError::RiskRejected(Reject::InsufficientUsd))
        )))
    ));

    assert_eq!(reviewer.last_sequence(), 4);
}

#[test]
fn failed_pauli_preparation_is_not_journaled() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let mut reviewer = DurableReviewer::create(&path, PORTFOLIO, 32).unwrap();

    reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW).unwrap();

    let before = fs::read(&path).unwrap();

    assert!(matches!(
        reviewer.prepare_and_consume(
            &approval_id(1),
            &original,
            &policy,
            &snapshot,
            &limits(899),
            NOW + 1,
        ),
        Err(DurableError::Pauli(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), before);

    assert_eq!(reviewer.last_sequence(), 2);

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );
}

#[test]
fn modified_intent_cannot_consume_durable_reservation() {
    let temporary = TempJournal::new();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let modified = intent(1, 9_999);

    let mut reviewer = DurableReviewer::create(temporary.path(), PORTFOLIO, 32).unwrap();

    reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW).unwrap();

    assert!(matches!(
        reviewer.prepare_and_consume(
            &approval_id(1),
            &modified,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        ),
        Err(DurableError::Registry(RegistryError::FingerprintMismatch))
    ));

    assert_eq!(reviewer.last_sequence(), 2);
}

#[test]
fn changed_policy_prevents_durable_consumption() {
    let temporary = TempJournal::new();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let mut reviewer = DurableReviewer::create(temporary.path(), PORTFOLIO, 32).unwrap();

    reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW).unwrap();

    let mut changed = policy.clone();

    changed.enabled = false;

    changed.version += 1;

    assert!(matches!(
        reviewer.prepare_and_consume(
            &approval_id(1),
            &original,
            &changed,
            &snapshot,
            &limits(900),
            NOW + 1,
        ),
        Err(DurableError::Persistence(ReplayError::Event(
            EventError::Registry(RegistryError::EvidenceChanged)
        )))
    ));

    assert_eq!(reviewer.last_sequence(), 2);

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );
}

#[test]
fn recovery_rejects_wrong_portfolio_scope() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    {
        let _reviewer = DurableReviewer::create(&path, PORTFOLIO, 32).unwrap();
    }

    assert!(matches!(
        DurableReviewer::recover(&path, "22222222-2222-2222-2222-222222222222",),
        Err(DurableError::WrongJournalPortfolio)
    ));
}

#[test]
fn expired_reservation_can_be_durably_released() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let expires_at;

    {
        let mut reviewer = DurableReviewer::create(&path, PORTFOLIO, 32).unwrap();

        let reservation = reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW).unwrap();

        expires_at = reservation.record.expires_at();
    }

    {
        let mut reviewer = DurableReviewer::recover(&path, PORTFOLIO).unwrap();

        assert!(matches!(
            reviewer.prepare_and_consume(
                &approval_id(1),
                &original,
                &policy,
                &snapshot,
                &limits(900),
                expires_at,
            ),
            Err(DurableError::Registry(RegistryError::ApprovalExpired))
        ));

        let sequence = reviewer
            .expire_unconsumed(&approval_id(1), expires_at)
            .unwrap();

        assert_eq!(sequence, 3);
    }

    let reviewer = DurableReviewer::recover(&path, PORTFOLIO).unwrap();

    assert!(!reviewer.registry().is_busy());

    assert_eq!(
        reviewer.registry().get("approval-1").unwrap().state(),
        ApprovalState::ExpiredBeforeConsume { at: expires_at }
    );
}

#[test]
fn corrupted_journal_blocks_durable_reviewer_recovery() {
    let temporary = TempJournal::new();

    let path = temporary.path();

    {
        let _reviewer = DurableReviewer::create(&path, PORTFOLIO, 32).unwrap();
    }

    let mut bytes = fs::read(&path).unwrap();

    *bytes.last_mut().unwrap() ^= 1;

    fs::write(&path, bytes).unwrap();

    assert!(matches!(
        DurableReviewer::recover(&path, PORTFOLIO,),
        Err(DurableError::Persistence(ReplayError::Journal(
            JournalError::BadChecksum
        )))
    ));
}

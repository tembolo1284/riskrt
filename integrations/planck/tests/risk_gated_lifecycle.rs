#[path = "../fixtures/tcp.rs"]
mod tcp_fixture;

#[path = "../fixtures/peer.rs"]
mod peer;

use pauli_planck::{CancelPlan, PaperWriteOutcome, TcpSession};

use riskrt_crypto::Asset;

use riskrt_planck::reconcile_registered;

use riskrt_planck::gate::{
    ApprovedRiskSend, CancelJournals, GateError, RiskSendDisposition, cancel_working,
    prepare_risk_send, receive_and_reconcile, send_risk_gated,
};

use tcp_fixture::{
    APPROVAL_ID, FILL_LOTS, INITIAL_CASH, INITIAL_HOLD, PARTIAL_HOLD, REMAINING_CASH, TOKEN,
    TcpFixture, TestDirectory, WIRE_ID, clock, risk_order,
};

use peer::{Scenario, TIMEOUT};

fn approve(fixture: &TcpFixture) -> ApprovedRiskSend {
    let plan = prepare_risk_send(
        &fixture.paper,
        &fixture.registry,
        &fixture.reports,
        risk_order(),
        10_000,
    )
    .unwrap();

    let confirmation = plan.confirmation();

    plan.approve(&confirmation).unwrap()
}

#[test]
fn partial_fill_and_cancellation_reconcile_exactly() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let approved = approve(&fixture);

    // A second local confirmation must not authorize
    // a second consumption of the same risk approval.
    let duplicate = approve(&fixture);

    let (address, venue) = peer::spawn(Scenario::PartialAndCancel);

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    let sent = send_risk_gated(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approved,
    )
    .unwrap();

    assert_eq!(sent.disposition(), RiskSendDisposition::WriteCompleted,);

    assert!(fixture.claims.is_claimed(WIRE_ID));

    assert!(
        fixture
            .paper
            .approval(APPROVAL_ID)
            .unwrap()
            .unwrap()
            .is_consumed()
    );

    assert!(matches!(
        send_risk_gated(
            &mut fixture.paper,
            &mut session,
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            duplicate,
        ),
        Err(GateError::ApprovalNotReserved)
    ));

    let accepted = receive_and_reconcile(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &mut fixture.reports,
        &fixture.claims,
        &risk_order(),
    )
    .unwrap();

    assert_eq!(accepted.report_sequence, Some(1));

    let fill = receive_and_reconcile(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &mut fixture.reports,
        &fixture.claims,
        &risk_order(),
    )
    .unwrap();

    assert_eq!(fill.report_sequence, Some(2));

    let status = fixture.paper.status().unwrap();

    assert_eq!(status.ledger.cash_usd_atoms, REMAINING_CASH,);

    assert_eq!(status.ledger.held_usd_atoms, PARTIAL_HOLD,);

    assert_eq!(
        status.ledger.asset(Asset::Btc).unwrap().position_atoms,
        u128::from(FILL_LOTS),
    );

    let cancel = CancelPlan::prepare(
        &fixture.claims,
        &fixture.registry,
        &fixture.reports,
        WIRE_ID,
        10_000,
    )
    .unwrap();

    let confirmation = cancel.confirmation();

    let approved_cancel = cancel.approve(&confirmation).unwrap();

    let canceled = cancel_working(
        &fixture.paper,
        &mut session,
        &fixture.registry,
        &fixture.reports,
        CancelJournals {
            submissions: &fixture.claims,

            cancellations: &mut fixture.cancels,
        },
        &risk_order(),
        approved_cancel,
    )
    .unwrap();

    assert_eq!(canceled.outcome, PaperWriteOutcome::WriteCompleted,);

    assert!(canceled.persistence.is_ok());

    // Sending a cancellation must not release funds.
    assert_eq!(
        fixture.paper.status().unwrap().ledger.held_usd_atoms,
        PARTIAL_HOLD,
    );

    let terminal = receive_and_reconcile(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &mut fixture.reports,
        &fixture.claims,
        &risk_order(),
    )
    .unwrap();

    assert_eq!(terminal.report_sequence, Some(3));

    let final_status = fixture.paper.status().unwrap();

    assert!(final_status.ledger.is_idle());

    assert_eq!(final_status.ledger.held_usd_atoms, 0,);

    assert_eq!(final_status.ledger.available_usd_atoms, REMAINING_CASH,);

    assert!(
        fixture
            .paper
            .approval(APPROVAL_ID)
            .unwrap()
            .unwrap()
            .is_terminal()
    );

    session.close();

    drop(session);

    venue.join().unwrap();

    drop(fixture);

    let recovered = TcpFixture::recover(directory.path());

    assert_eq!(recovered.paper.status().unwrap(), final_status,);

    let before = recovered.paper.last_sequence();

    let mut recovered = recovered;

    reconcile_registered(
        &mut recovered.paper,
        &recovered.registry,
        &recovered.reports,
        WIRE_ID,
        APPROVAL_ID,
        clock(),
    )
    .unwrap();

    assert_eq!(recovered.paper.last_sequence(), before,);
}

#[test]
fn disconnect_before_acceptance_retains_consumed_hold() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let approved = approve(&fixture);

    let (address, venue) = peer::spawn(Scenario::DisconnectAfterOrder);

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    let sent = send_risk_gated(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approved,
    )
    .unwrap();

    assert_eq!(sent.disposition(), RiskSendDisposition::WriteCompleted,);

    assert!(
        receive_and_reconcile(
            &mut fixture.paper,
            &mut session,
            &fixture.registry,
            &mut fixture.reports,
            &fixture.claims,
            &risk_order(),
        )
        .is_err()
    );

    assert!(
        fixture
            .paper
            .approval(APPROVAL_ID)
            .unwrap()
            .unwrap()
            .is_consumed()
    );

    assert_eq!(
        fixture.paper.status().unwrap().ledger.held_usd_atoms,
        INITIAL_HOLD,
    );

    session.close();

    drop(session);

    venue.join().unwrap();

    drop(fixture);

    let recovered = TcpFixture::recover(directory.path());

    assert!(recovered.claims.is_claimed(WIRE_ID));

    assert_eq!(
        recovered.paper.status().unwrap().ledger.cash_usd_atoms,
        INITIAL_CASH,
    );

    assert_eq!(
        recovered.paper.status().unwrap().ledger.held_usd_atoms,
        INITIAL_HOLD,
    );

    assert!(matches!(
        prepare_risk_send(
            &recovered.paper,
            &recovered.registry,
            &recovered.reports,
            risk_order(),
            5_000,
        ),
        Err(GateError::ApprovalNotReserved)
    ));
}

#[test]
fn identity_refusals_after_send_do_not_release_or_repeat() {
    use pauli_planck::PlanckError;
    use planck_wire::LoginRejectReason;
    use std::fs;

    let directory = TestDirectory::new();
    let mut fixture = TcpFixture::create(directory.path());
    fixture.admit();
    let approved = approve(&fixture);
    let (address, venue) = peer::spawn(Scenario::DisconnectAfterOrder);
    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();
    let sent = send_risk_gated(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approved,
    )
    .unwrap();
    assert_eq!(sent.disposition(), RiskSendDisposition::WriteCompleted);
    assert!(session.receive(&mut fixture.reports).is_err());
    drop(session);
    venue.join().unwrap();
    drop(fixture);

    let files = [
        "ids.journal",
        "orders.journal",
        "reports.journal",
        "claims.journal",
        "cancels.journal",
        "riskrt.paper",
    ];
    let snapshot = || files.map(|name| fs::read(directory.path().join(name)).unwrap());
    let before = snapshot();
    for reason in [
        LoginRejectReason::WrongVenue,
        LoginRejectReason::StaleVenue,
        LoginRejectReason::TwinVenue,
    ] {
        let recovered = TcpFixture::recover(directory.path());
        let (address, venue) = peer::refuse_login(reason);
        assert!(matches!(
            TcpSession::connect(address, &recovered.ids, Some(recovered.reports.checkpoint()), TOKEN, TIMEOUT),
            Err(PlanckError::LoginRefused(actual)) if actual == reason
        ));
        venue.join().unwrap();
        assert!(recovered.claims.is_claimed(WIRE_ID));
        assert!(recovered.reports.reports().is_empty());
        assert!(
            recovered
                .paper
                .approval(APPROVAL_ID)
                .unwrap()
                .unwrap()
                .is_consumed()
        );
        assert_eq!(
            recovered.paper.status().unwrap().ledger.held_usd_atoms,
            INITIAL_HOLD
        );
        assert!(matches!(
            prepare_risk_send(
                &recovered.paper,
                &recovered.registry,
                &recovered.reports,
                risk_order(),
                5_000
            ),
            Err(GateError::ApprovalNotReserved)
        ));
        drop(recovered);
        assert_eq!(snapshot(), before);
    }
}

#[test]
fn recovery_applies_durable_unreconciled_execution() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let approved = approve(&fixture);

    let (address, venue) = peer::spawn(Scenario::PartialAndDisconnect);

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    let sent = send_risk_gated(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approved,
    )
    .unwrap();

    assert_eq!(sent.disposition(), RiskSendDisposition::WriteCompleted,);

    // Deliberately persist reports only, without
    // invoking riskrt reconciliation.
    for expected in 1..=2 {
        let observed = session.receive(&mut fixture.reports).unwrap();

        assert_eq!(observed.persistence.unwrap(), Some(expected),);
    }

    assert_eq!(
        fixture.paper.status().unwrap().ledger.cash_usd_atoms,
        INITIAL_CASH,
    );

    session.close();

    drop(session);

    venue.join().unwrap();

    drop(fixture);

    let mut recovered = TcpFixture::recover(directory.path());

    reconcile_registered(
        &mut recovered.paper,
        &recovered.registry,
        &recovered.reports,
        WIRE_ID,
        APPROVAL_ID,
        clock(),
    )
    .unwrap();

    let status = recovered.paper.status().unwrap();

    assert_eq!(status.ledger.cash_usd_atoms, REMAINING_CASH,);

    assert_eq!(status.ledger.held_usd_atoms, PARTIAL_HOLD,);

    assert_eq!(
        status.ledger.asset(Asset::Btc).unwrap().position_atoms,
        u128::from(FILL_LOTS),
    );

    assert!(!status.ledger.is_idle());

    let sequence = status.last_sequence;

    // Reconciliation must be idempotent.
    reconcile_registered(
        &mut recovered.paper,
        &recovered.registry,
        &recovered.reports,
        WIRE_ID,
        APPROVAL_ID,
        clock(),
    )
    .unwrap();

    assert_eq!(recovered.paper.last_sequence(), sequence,);
}

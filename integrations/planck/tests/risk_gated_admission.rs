#[path = "../fixtures/tcp.rs"]
mod tcp_fixture;

#[path = "../fixtures/peer.rs"]
mod peer;

use pauli_planck::TcpSession;

use riskrt_planck::gate::{GateError, prepare_risk_send, send_risk_gated};

use tcp_fixture::{APPROVAL_ID, INITIAL_HOLD, TOKEN, TcpFixture, TestDirectory, risk_order};

use peer::{Scenario, TIMEOUT};

#[test]
fn missing_risk_approval_prevents_preparation() {
    let directory = TestDirectory::new();

    let fixture = TcpFixture::create(directory.path());

    let error = prepare_risk_send(
        &fixture.paper,
        &fixture.registry,
        &fixture.reports,
        risk_order(),
        5_000,
    )
    .unwrap_err();

    assert!(matches!(error, GateError::UnknownApproval));

    assert!(fixture.claims.is_empty());

    assert!(fixture.paper.status().unwrap().ledger.is_idle());
}

#[test]
fn preparation_does_not_consume_risk_or_claim_send() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let plan = prepare_risk_send(
        &fixture.paper,
        &fixture.registry,
        &fixture.reports,
        risk_order(),
        5_000,
    )
    .unwrap();

    assert!(plan.expires_ms() <= plan.risk_deadline_ms());

    assert_eq!(plan.approval_id(), APPROVAL_ID);

    let confirmation = plan.confirmation();

    let _approved = plan.approve(&confirmation).unwrap();

    let approval = fixture.paper.approval(APPROVAL_ID).unwrap().unwrap();

    assert!(approval.is_reserved());

    assert!(fixture.claims.is_empty());

    assert_eq!(
        fixture.paper.status().unwrap().ledger.held_usd_atoms,
        INITIAL_HOLD,
    );
}

#[test]
fn incorrect_confirmation_is_rejected() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let plan = prepare_risk_send(
        &fixture.paper,
        &fixture.registry,
        &fixture.reports,
        risk_order(),
        5_000,
    )
    .unwrap();

    assert!(matches!(
        plan.approve("APPROVE SOMETHING ELSE"),
        Err(GateError::ConfirmationMismatch)
    ));

    assert!(
        fixture
            .paper
            .approval(APPROVAL_ID)
            .unwrap()
            .unwrap()
            .is_reserved()
    );

    assert!(fixture.claims.is_empty());
}

#[test]
fn changed_report_clock_invalidates_the_binding() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let mut order = risk_order();

    order.clock.ticks_per_second += 1;

    assert!(
        prepare_risk_send(
            &fixture.paper,
            &fixture.registry,
            &fixture.reports,
            order,
            5_000,
        )
        .is_err()
    );

    assert!(fixture.claims.is_empty());
}

#[test]
fn incomplete_replay_prevents_risk_consumption() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let plan = prepare_risk_send(
        &fixture.paper,
        &fixture.registry,
        &fixture.reports,
        risk_order(),
        10_000,
    )
    .unwrap();

    let confirmation = plan.confirmation();

    let approved = plan.approve(&confirmation).unwrap();

    let (address, venue) = peer::spawn(Scenario::IncompleteReplay);

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    assert!(!session.replay_complete());

    let result = send_risk_gated(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approved,
    );

    assert!(matches!(
        result,
        Err(GateError::InvalidState("venue replay is incomplete"))
    ));

    assert!(
        fixture
            .paper
            .approval(APPROVAL_ID)
            .unwrap()
            .unwrap()
            .is_reserved()
    );

    assert!(fixture.claims.is_empty());

    session.close();

    venue.join().unwrap();
}

#[test]
fn closed_session_prevents_risk_consumption() {
    let directory = TestDirectory::new();

    let mut fixture = TcpFixture::create(directory.path());

    fixture.admit();

    let plan = prepare_risk_send(
        &fixture.paper,
        &fixture.registry,
        &fixture.reports,
        risk_order(),
        10_000,
    )
    .unwrap();

    let confirmation = plan.confirmation();

    let approved = plan.approve(&confirmation).unwrap();

    let (address, venue) = peer::spawn(Scenario::NoOrder);

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    session.close();

    assert!(matches!(
        send_risk_gated(
            &mut fixture.paper,
            &mut session,
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            approved,
        ),
        Err(GateError::InvalidState("TCP session is closed"))
    ));

    assert!(
        fixture
            .paper
            .approval(APPROVAL_ID)
            .unwrap()
            .unwrap()
            .is_reserved()
    );

    assert!(fixture.claims.is_empty());

    venue.join().unwrap();
}

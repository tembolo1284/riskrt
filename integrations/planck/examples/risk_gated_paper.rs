#[path = "../fixtures/tcp.rs"]
mod tcp_fixture;

#[path = "../fixtures/peer.rs"]
mod peer;

use pauli_planck::{CancelPlan, PaperWriteOutcome, TcpSession};

use riskrt_crypto::Asset;

use riskrt_crypto::ledger::{USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR};

use riskrt_planck::gate::{
    CancelJournals, RiskSendDisposition, cancel_working, prepare_risk_send, receive_and_reconcile,
    send_risk_gated,
};

use tcp_fixture::{
    FILL_LOTS, REMAINING_CASH, TOKEN, TcpFixture, TestDirectory, WIRE_ID, risk_order,
};

use peer::{Scenario, TIMEOUT};

fn usd(atoms: u128) -> String {
    format!(
        "${}.{:02}",
        atoms / USD_ATOMS_PER_DOLLAR,
        (atoms % USD_ATOMS_PER_DOLLAR) / USD_ATOMS_PER_CENT,
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::new();

    println!("riskrt -> Pauli risk-gated paper TCP");
    println!("==================================");
    println!("Mode: controlled loopback protocol peer");
    println!("Journal directory: {}", directory.path().display(),);

    let mut fixture = TcpFixture::create(directory.path());

    let admission = fixture.admit();

    let initial = fixture.paper.status()?;

    println!();
    println!("Pre-trade risk: PASSED");
    println!("  Approval: {}", admission.intent.order.approval_id,);
    println!("  Policy version: {}", admission.assessment.policy_version,);
    println!(
        "  Order notional: {} cents",
        admission.assessment.limit_notional_cents,
    );
    println!("  Reserved cash: {}", usd(initial.ledger.held_usd_atoms),);
    println!(
        "  Available cash: {}",
        usd(initial.ledger.available_usd_atoms),
    );

    let plan = prepare_risk_send(
        &fixture.paper,
        &fixture.registry,
        &fixture.reports,
        risk_order(),
        15_000,
    )?;

    assert!(plan.expires_ms() <= plan.risk_deadline_ms());

    println!();
    println!("Risk-bound execution plan: PASSED");
    println!("  Risk fingerprint: {}", plan.fingerprint(),);
    println!("  Pauli plan digest: {}", plan.plan_digest(),);
    println!("  Deadline bounded by risk approval: true");

    // Automatic confirmation is used exclusively by
    // this controlled synthetic demonstration.
    let confirmation = plan.confirmation();

    let approved = plan.approve(&confirmation)?;

    let (address, venue) = peer::spawn(Scenario::PartialAndCancel);

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )?;

    let submitted = send_risk_gated(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approved,
    )?;

    println!();
    println!("Risk approval consumption: PASSED");
    println!("  Consumed at: {}", submitted.permit.consumed_at,);

    assert_eq!(submitted.disposition(), RiskSendDisposition::WriteCompleted,);

    println!("Durable send claim: PASSED");
    println!("TCP order transmission: PASSED");

    let accepted = receive_and_reconcile(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &mut fixture.reports,
        &fixture.claims,
        &risk_order(),
    )?;

    println!();
    println!("Venue acceptance report: {:?}", accepted.report_sequence,);

    let fill = receive_and_reconcile(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &mut fixture.reports,
        &fixture.claims,
        &risk_order(),
    )?;

    let partial = fixture.paper.status()?;

    println!("Execution report: {:?}", fill.report_sequence,);

    println!("Partial fill accounting: PASSED");
    println!("  Settled cash: {}", usd(partial.ledger.cash_usd_atoms),);
    println!("  Outstanding hold: {}", usd(partial.ledger.held_usd_atoms),);
    println!(
        "  Available cash: {}",
        usd(partial.ledger.available_usd_atoms),
    );
    println!(
        "  BTC position atoms: {}",
        partial.ledger.asset(Asset::Btc).unwrap().position_atoms,
    );

    let cancellation = CancelPlan::prepare(
        &fixture.claims,
        &fixture.registry,
        &fixture.reports,
        WIRE_ID,
        10_000,
    )?;

    let confirmation = cancellation.confirmation();

    let approved_cancel = cancellation.approve(&confirmation)?;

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
    )?;

    assert_eq!(canceled.outcome, PaperWriteOutcome::WriteCompleted,);

    canceled.persistence?;

    println!();
    println!("Supervised cancellation send: PASSED");
    println!("Reservation retained until confirmation");

    let terminal = receive_and_reconcile(
        &mut fixture.paper,
        &mut session,
        &fixture.registry,
        &mut fixture.reports,
        &fixture.claims,
        &risk_order(),
    )?;

    let final_status = fixture.paper.status()?;

    assert!(final_status.ledger.is_idle());

    assert_eq!(final_status.ledger.held_usd_atoms, 0,);

    assert_eq!(final_status.ledger.cash_usd_atoms, REMAINING_CASH,);

    assert_eq!(
        final_status
            .ledger
            .asset(Asset::Btc)
            .unwrap()
            .position_atoms,
        u128::from(FILL_LOTS),
    );

    println!("Cancellation report: {:?}", terminal.report_sequence,);

    println!("Terminal reconciliation: PASSED");

    println!(
        "  Settled cash: {}",
        usd(final_status.ledger.cash_usd_atoms),
    );
    println!(
        "  Available cash: {}",
        usd(final_status.ledger.available_usd_atoms),
    );
    println!(
        "  Outstanding hold: {}",
        usd(final_status.ledger.held_usd_atoms),
    );
    println!(
        "  BTC position atoms: {}",
        final_status
            .ledger
            .asset(Asset::Btc)
            .unwrap()
            .position_atoms,
    );

    session.close();

    drop(session);

    venue.join().expect("controlled peer failed");

    drop(fixture);

    let recovered = TcpFixture::recover(directory.path());

    assert_eq!(recovered.paper.status()?, final_status,);

    println!();
    println!("Cross-journal recovery: PASSED");
    println!(
        "  Risk journal sequence: {}",
        recovered.paper.last_sequence(),
    );
    println!(
        "  Next venue report: {}",
        recovered.reports.checkpoint().next_report(),
    );
    println!("  Active reservation: false");

    println!();
    println!("Risk-gated paper TCP complete.");
    println!("No Coinbase order was transmitted.");
    println!("No actual matching-engine fill was generated.");

    Ok(())
}

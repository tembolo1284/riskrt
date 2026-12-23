//! Actual risk-gated two-client Planck execution
//! and independent process recovery.

use std::fs;

use pauli_planck::{
    CancelPlan, OrderRegistry, PaperClaims, PaperWriteOutcome, ReportJournal, TcpSession,
};

use riskrt_crypto::Asset;

use riskrt_crypto::ledger::durable::HaltReason;

use riskrt_crypto::ledger::durable::paper::PaperCoordinator;

use riskrt_planck::reconcile_registered;

use riskrt_planck::gate::{
    CancelJournals, RiskSendDisposition, cancel_working, prepare_risk_send, send_risk_gated,
};

use super::evidence::{validate_live_clock, verify_maker_working, verify_match, wall_clock_ns};

use super::input::{LabInput, invalid};

use super::model::{
    INITIAL_CASH, LabResult, MAKER_INITIAL_HOLD, MAKER_PARTIAL_HOLD, PLAN_LIFETIME_MS, Role,
    TAKER_FEE, TAKER_LOTS, TRADE_QUOTE, WIRE_ID, report_clock,
};

use super::receipt::{completed_receipt, write_receipt};

use super::store::{ClientStore, connect, require_ready};

fn submit(
    paper: &mut PaperCoordinator,
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    claims: &mut PaperClaims,
    role: Role,
) -> LabResult<()> {
    let plan = prepare_risk_send(
        paper,
        registry,
        reports,
        role.risk_order(),
        PLAN_LIFETIME_MS,
    )?;

    println!(
        "{} risk fingerprint: {}",
        role.directory(),
        plan.fingerprint(),
    );

    // Automatic confirmation is restricted to this
    // fixed fictional local experiment.
    let confirmation = plan.confirmation();

    let approved = plan.approve(&confirmation)?;

    let receipt = send_risk_gated(paper, session, registry, reports, claims, approved)?;

    let disposition = receipt.disposition();

    println!("{} risk consumption: PASSED", role.directory(),);

    println!("{} write disposition: {:?}", role.directory(), disposition,);

    if disposition != RiskSendDisposition::WriteCompleted {
        return Err(invalid("submission incomplete; no retry permitted").into());
    }

    Ok(())
}

/// Persist a real-engine report, validate its raw
/// nanosecond timestamp, then apply risk accounting.
///
/// This laboratory uses an explicit clock-validation
/// step before the existing reconciliation adapter.
fn observe(
    paper: &mut PaperCoordinator,
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &mut ReportJournal,
    claims: &PaperClaims,
    role: Role,
) -> LabResult<()> {
    let approval = paper
        .approval(role.approval_id())?
        .ok_or_else(|| invalid("missing active risk approval"))?;

    if !approval.is_consumed()
        || !claims.is_claimed(WIRE_ID)
        || claims.write_outcome(WIRE_ID) == Some(PaperWriteOutcome::NotSent)
    {
        return Err(invalid("observation lacks a consumed approval or send claim").into());
    }

    claims.ensure_healthy()?;

    let observed = session.receive(reports)?;

    let sequence = observed
        .persistence?
        .ok_or_else(|| invalid("expected a durable execution report"))?;

    let last = reports
        .reports()
        .last()
        .ok_or_else(|| invalid("empty durable report history"))?;

    if last.sequence != sequence || last.message != observed.message {
        session.close();

        paper.require_reconciliation(HaltReason::FillRejected)?;

        return Err(invalid("durable execution observation mismatch").into());
    }

    if let Err(error) = validate_live_clock(observed.message, wall_clock_ns()?) {
        session.close();

        paper.require_reconciliation(HaltReason::FillRejected)?;

        return Err(error.into());
    }

    reconcile_registered(
        paper,
        registry,
        reports,
        WIRE_ID,
        role.approval_id(),
        report_clock(),
    )?;

    println!(
        "{} report {}: {:?}",
        role.directory(),
        sequence,
        observed.message,
    );

    Ok(())
}

pub fn execute(input: &LabInput) -> LabResult<()> {
    // A failed or completed experiment cannot be
    // silently reopened as a new execution attempt.
    fs::create_dir(&input.state_dir)?;

    let mut maker = ClientStore::create(
        &input.state_dir,
        Role::Maker,
        input.endpoint,
        input.tokens[0],
    )?;

    let mut taker = ClientStore::create(
        &input.state_dir,
        Role::Taker,
        input.endpoint,
        input.tokens[1],
    )?;

    if maker.reports.checkpoint().epoch() != taker.reports.checkpoint().epoch() {
        return Err(invalid("initial venue epochs do not agree").into());
    }

    maker.register(Role::Maker)?;

    taker.register(Role::Taker)?;

    let maker_approval = maker.admit(Role::Maker)?;

    let taker_approval = taker.admit(Role::Taker)?;

    let maker_initial = maker.paper.status()?;

    let taker_initial = taker.paper.status()?;

    let taker_inventory = taker_initial
        .ledger
        .asset(Asset::Btc)
        .ok_or_else(|| invalid("missing taker inventory"))?;

    if maker_initial.ledger.held_usd_atoms != MAKER_INITIAL_HOLD
        || taker_initial.ledger.held_usd_atoms != TAKER_FEE
        || taker_inventory.held_atoms != u128::from(TAKER_LOTS)
    {
        return Err(invalid("initial risk reservation mismatch").into());
    }

    println!("Maker pre-trade approval: PASSED");
    println!("  Approval: {}", maker_approval.intent.order.approval_id,);

    println!("Taker pre-trade approval: PASSED");
    println!("  Approval: {}", taker_approval.intent.order.approval_id,);

    let mut maker_session = connect(
        input.endpoint,
        &maker.ids,
        Some(maker.reports.checkpoint()),
        input.tokens[0],
    )?;

    let mut taker_session = connect(
        input.endpoint,
        &taker.ids,
        Some(taker.reports.checkpoint()),
        input.tokens[1],
    )?;

    require_ready(&maker_session, 0)?;

    require_ready(&taker_session, 0)?;

    // First establish an actual resting maker order.
    submit(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &maker.reports,
        &mut maker.claims,
        Role::Maker,
    )?;

    observe(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &mut maker.reports,
        &maker.claims,
        Role::Maker,
    )?;

    let maker_order_id = verify_maker_working(&maker.messages())?;

    println!("Actual maker accepted: {maker_order_id}",);

    // Submit the independently risk-approved sell
    // order. The matching engine determines the fill.
    submit(
        &mut taker.paper,
        &mut taker_session,
        &taker.registry,
        &taker.reports,
        &mut taker.claims,
        Role::Taker,
    )?;

    // Taker acceptance and complete execution.
    for _ in 0..2 {
        observe(
            &mut taker.paper,
            &mut taker_session,
            &taker.registry,
            &mut taker.reports,
            &taker.claims,
            Role::Taker,
        )?;
    }

    // Maker receives its independent partial fill.
    observe(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &mut maker.reports,
        &maker.claims,
        Role::Maker,
    )?;

    let trade = verify_match(&maker.messages(), &taker.messages())?;

    if trade.maker_order_id != maker_order_id {
        return Err(invalid("maker venue identity changed").into());
    }

    println!("Actual Planck match: PASSED");
    println!("  Match ID: {}", trade.match_id);
    println!("  Filled lots: {}", trade.quantity);
    println!("  Price ticks: {}", trade.price_ticks);

    let maker_partial = maker.paper.status()?;

    let taker_terminal = taker.paper.status()?;

    if maker_partial.ledger.cash_usd_atoms != INITIAL_CASH - TRADE_QUOTE
        || maker_partial.ledger.held_usd_atoms != MAKER_PARTIAL_HOLD
        || taker_terminal.ledger.cash_usd_atoms != INITIAL_CASH + TRADE_QUOTE
        || !taker_terminal.ledger.is_idle()
    {
        return Err(invalid("partial execution accounting mismatch").into());
    }

    println!("Partial and full risk accounting: PASSED");

    // Cancel only the maker's remaining exposure.
    let cancel = CancelPlan::prepare(
        &maker.claims,
        &maker.registry,
        &maker.reports,
        WIRE_ID,
        PLAN_LIFETIME_MS,
    )?;

    let confirmation = cancel.confirmation();

    let approved_cancel = cancel.approve(&confirmation)?;

    let cancellation = cancel_working(
        &maker.paper,
        &mut maker_session,
        &maker.registry,
        &maker.reports,
        CancelJournals {
            submissions: &maker.claims,

            cancellations: &mut maker.cancels,
        },
        &Role::Maker.risk_order(),
        approved_cancel,
    )?;

    if cancellation.outcome != PaperWriteOutcome::WriteCompleted {
        return Err(invalid("cancellation write incomplete").into());
    }

    cancellation.persistence?;

    // Sending a cancel must not release the hold.
    if maker.paper.status()?.ledger.held_usd_atoms != MAKER_PARTIAL_HOLD {
        return Err(invalid("reservation released before confirmation").into());
    }

    observe(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &mut maker.reports,
        &maker.claims,
        Role::Maker,
    )?;

    maker_session.close();

    taker_session.close();

    drop(maker_session);

    drop(taker_session);

    let receipt = completed_receipt(&maker, &taker)?;

    write_receipt(&input.state_dir, "executed.receipt", &receipt)?;

    print!("{receipt}");

    println!("Cash conservation: PASSED");
    println!("BTC conservation: PASSED");
    println!("Terminal reconciliation: PASSED");
    println!("ACTUAL PLANCK RISK EXECUTION PASSED");

    Ok(())
}

pub fn recover(input: &LabInput) -> LabResult<()> {
    // Independent process recovery creates no order
    // identifiers, approvals or transmission claims.

    let original = fs::read_to_string(input.state_dir.join("executed.receipt"))?;

    let mut maker = ClientStore::recover(&input.state_dir, Role::Maker)?;

    let mut taker = ClientStore::recover(&input.state_dir, Role::Taker)?;

    let maker_before = maker.paper.status()?;

    let taker_before = taker.paper.status()?;

    // Persisted report evidence must be idempotent.
    reconcile_registered(
        &mut maker.paper,
        &maker.registry,
        &maker.reports,
        WIRE_ID,
        Role::Maker.approval_id(),
        report_clock(),
    )?;

    reconcile_registered(
        &mut taker.paper,
        &taker.registry,
        &taker.reports,
        WIRE_ID,
        Role::Taker.approval_id(),
        report_clock(),
    )?;

    if maker.paper.status()? != maker_before || taker.paper.status()? != taker_before {
        return Err(invalid("historical evidence mutated recovered accounting").into());
    }

    let recovered = completed_receipt(&maker, &taker)?;

    if recovered != original {
        return Err(invalid("execution and recovery receipts differ").into());
    }

    // Independently confirm both recovered report
    // checkpoints against the same running venue.
    let mut maker_session = connect(
        input.endpoint,
        &maker.ids,
        Some(maker.reports.checkpoint()),
        input.tokens[0],
    )?;

    let mut taker_session = connect(
        input.endpoint,
        &taker.ids,
        Some(taker.reports.checkpoint()),
        input.tokens[1],
    )?;

    require_ready(&maker_session, WIRE_ID)?;

    require_ready(&taker_session, WIRE_ID)?;

    if maker_session.checkpoint() != maker.reports.checkpoint()
        || taker_session.checkpoint() != taker.reports.checkpoint()
    {
        return Err(invalid("venue resume checkpoint mismatch").into());
    }

    maker_session.close();

    taker_session.close();

    write_receipt(&input.state_dir, "recovered.receipt", &recovered)?;

    print!("{recovered}");

    println!("Twelve durable journals recovered: PASSED");
    println!("Historical reconciliation: PASSED");
    println!("Same-epoch venue resume: PASSED");
    println!("Receipt equality: PASSED");
    println!("Submission requests transmitted: 0");
    println!("Cancellation requests transmitted: 0");
    println!("ACTUAL PLANCK RISK RECOVERY PASSED");

    Ok(())
}

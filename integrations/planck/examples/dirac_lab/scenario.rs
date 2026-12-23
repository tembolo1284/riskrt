//! Shared end-to-end paper integration and recovery.

use std::fs;

use pauli_planck::{
    CancelPlan,
    OrderRegistry,
    PaperClaims,
    PaperWriteOutcome,
    ReportJournal,
    TcpSession,
};

use riskrt_crypto::Reject;

use riskrt_crypto::ledger::durable::HaltReason;

use riskrt_crypto::ledger::durable::paper::{
    PaperCoordinator,
    PaperError,
};

use riskrt_planck::{
    IntegrationError,
    reconcile_registered,
};

use riskrt_planck::dirac::{
    DayProposal,
    DiracError,
    ReplayReview,
    read_day_proposal,
    review_registered_day,
};

use riskrt_planck::gate::{
    CancelJournals,
    RiskSendDisposition,
    cancel_working,
    prepare_risk_send,
    send_risk_gated,
    unix_millis,
};

use serde_json::{Value, json};

use super::evidence::{
    validate_live_clock,
    verify_maker_working,
    verify_match,
    wall_clock_ns,
};

use super::fixture::{
    ACCOUNT_ID,
    RUN_ID,
};

use super::input::{
    LabInput,
    invalid,
};

use super::model::{
    INITIAL_CASH,
    LabResult,
    MAKER_FEE,
    MAKER_INITIAL_HOLD,
    MAKER_LOTS,
    MAKER_PARTIAL_HOLD,
    PRICE_TICKS,
    Role,
    SYMBOL_ID,
    TRADE_QUOTE,
    WIRE_ID,
    independent_market,
    report_clock,
};

use super::next_order::register_next;

use super::receipt::{
    completed_receipt,
    write_json,
};

use super::store::{
    ClientStore,
    connect,
    require_ready,
};

fn load_proposal(
    input: &LabInput,
    sequence: u64,
) -> LabResult<DayProposal> {
    let root = input
        .state_dir
        .parent()
        .ok_or_else(|| {
            invalid("missing artifact directory")
        })?;

    let path = root.join(
        format!(
            "day-sequence-{sequence}.json",
        ),
    );

    let text = fs::read_to_string(path)?;

    let proposal = read_day_proposal(
        &text,
        RUN_ID,
        ACCOUNT_ID,
    )?;

    if proposal.sequence() != sequence
        || proposal.lots()
            != u64::from(MAKER_LOTS)
        || proposal.limit_ticks()
            != u64::try_from(PRICE_TICKS)?
    {
        return Err(
            invalid(
                "unexpected shared proposal fixture",
            )
            .into(),
        );
    }

    Ok(proposal)
}

fn send(
    paper: &mut PaperCoordinator,
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    claims: &mut PaperClaims,
    role: Role<'_>,
) -> LabResult<()> {
    let plan = prepare_risk_send(
        paper,
        registry,
        reports,
        role.risk_order(),
        3_000,
    )?;

    let confirmation =
        plan.confirmation();

    let approved =
        plan.approve(&confirmation)?;

    let result = send_risk_gated(
        paper,
        session,
        registry,
        reports,
        claims,
        approved,
    )?;

    if result.disposition()
        != RiskSendDisposition::WriteCompleted
    {
        return Err(
            invalid(
                "submission incomplete; no retry",
            )
            .into(),
        );
    }

    println!(
        "{} durable risk consumption and send: PASSED",
        role.directory(),
    );

    Ok(())
}

fn observe(
    paper: &mut PaperCoordinator,
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &mut ReportJournal,
    claims: &PaperClaims,
    role: Role<'_>,
) -> LabResult<()> {
    claims.ensure_healthy()?;

    let approval = paper
        .approval(&role.approval_id())?
        .ok_or_else(|| {
            invalid(
                "missing consumed approval",
            )
        })?;

    if !approval.is_consumed()
        || !claims.is_claimed(WIRE_ID)
        || claims.write_outcome(WIRE_ID)
            == Some(PaperWriteOutcome::NotSent)
    {
        return Err(
            invalid(
                "execution lacks a valid send claim",
            )
            .into(),
        );
    }

    let report = session.receive(reports)?;

    let sequence = report
        .persistence?
        .ok_or_else(|| {
            invalid(
                "expected durable execution report",
            )
        })?;

    let last = reports
        .reports()
        .last()
        .ok_or_else(|| {
            invalid(
                "missing persisted report",
            )
        })?;

    if last.sequence != sequence
        || last.message != report.message
    {
        session.close();

        paper.require_reconciliation(
            HaltReason::FillRejected,
        )?;

        return Err(
            invalid(
                "report persistence mismatch",
            )
            .into(),
        );
    }

    if let Err(error) =
        validate_live_clock(
            report.message,
            wall_clock_ns()?,
        )
    {
        session.close();

        paper.require_reconciliation(
            HaltReason::FillRejected,
        )?;

        return Err(error.into());
    }

    reconcile_registered(
        paper,
        registry,
        reports,
        WIRE_ID,
        &role.approval_id(),
        report_clock(),
    )?;

    println!(
        "{} report {}: {:?}",
        role.directory(),
        sequence,
        report.message,
    );

    Ok(())
}

pub fn execute(
    input: &LabInput,
) -> LabResult<()> {
    let proposal = load_proposal(
        input,
        2,
    )?;

    println!(
        "Dirac reproduction: PASSED",
    );

    println!(
        "Original proposal: {}",
        proposal.origin_id(),
    );

    println!(
        "DAY proposal: {}",
        proposal.proposal_id(),
    );

    let maker_role =
        Role::Maker(&proposal);

    let taker_role =
        Role::Taker;

    fs::create_dir(
        &input.state_dir,
    )?;

    let mut maker = ClientStore::create(
        &input.state_dir,
        maker_role,
        input.endpoint,
        input.tokens[0],
    )?;

    let mut taker = ClientStore::create(
        &input.state_dir,
        taker_role,
        input.endpoint,
        input.tokens[1],
    )?;

    maker.register(maker_role)?;

    taker.register(taker_role)?;

    let mut maker_session = connect(
        input.endpoint,
        &maker.ids,
        Some(
            maker.reports.checkpoint(),
        ),
        input.tokens[0],
    )?;

    let mut taker_session = connect(
        input.endpoint,
        &taker.ids,
        Some(
            taker.reports.checkpoint(),
        ),
        input.tokens[1],
    )?;

    require_ready(&maker_session, 0)?;

    require_ready(&taker_session, 0)?;

    if maker_session.checkpoint().epoch()
        != taker_session.checkpoint().epoch()
    {
        return Err(
            invalid(
                "venue epoch mismatch",
            )
            .into(),
        );
    }

    // Independent market evidence, not the embedded
    // Dirac research quote.
    let now = unix_millis()? / 1_000;

    let scope =
        maker.ids.scope().clone();

    let market = independent_market(
        &scope,
        101,
        now,
    )?;

    let admission = review_registered_day(
        &mut maker.paper,
        &maker.registry,
        &maker.reports,
        &proposal,
        market,
        ReplayReview {
            expected_scope: &scope,

            wire_client_id: WIRE_ID,

            expected_symbol_id: SYMBOL_ID,

            replay_now_ns:
                proposal.created_at_ns(),

            wall_now_seconds: now,

            clock: report_clock(),

            max_fee_usd_atoms: MAKER_FEE,
        },
    )?;

    if admission.reservation.hold
        .held_usd_atoms
        != MAKER_INITIAL_HOLD
    {
        return Err(
            invalid(
                "initial reservation mismatch",
            )
            .into(),
        );
    }

    println!(
        "Sequence 2 risk approval: PASSED",
    );

    println!(
        "Initial reservation: $9.09",
    );

    send(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &maker.reports,
        &mut maker.claims,
        maker_role,
    )?;

    observe(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &mut maker.reports,
        &maker.claims,
        maker_role,
    )?;

    verify_maker_working(
        &maker.messages(),
    )?;

    // Admit the synthetic seller using its own
    // separately funded paper portfolio.
    //
    // Avoid borrowing the entire ClientStore while
    // its TCP session borrows the identifier journal.
    let seller_now =
        unix_millis()? / 1_000;

    let seller_market =
        independent_market(
            taker.ids.scope(),
            1,
            seller_now,
        )?;

    riskrt_planck::admit_registered(
        &mut taker.paper,
        &taker.registry,
        &taker.reports,
        WIRE_ID,
        taker_role.correlation(
            seller_now,
        )?,
        seller_market,
        seller_now,
    )?;

    send(
        &mut taker.paper,
        &mut taker_session,
        &taker.registry,
        &taker.reports,
        &mut taker.claims,
        taker_role,
    )?;

    for _ in 0..2 {
        observe(
            &mut taker.paper,
            &mut taker_session,
            &taker.registry,
            &mut taker.reports,
            &taker.claims,
            taker_role,
        )?;
    }

    observe(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &mut maker.reports,
        &maker.claims,
        maker_role,
    )?;

    let trade = verify_match(
        &maker.messages(),
        &taker.messages(),
    )?;

    println!(
        "Actual Planck match: {}",
        trade.match_id,
    );

    let partial =
        maker.paper.status()?;

    if partial.ledger.cash_usd_atoms
        != INITIAL_CASH - TRADE_QUOTE
        || partial.ledger.held_usd_atoms
            != MAKER_PARTIAL_HOLD
    {
        return Err(
            invalid(
                "partial-fill accounting mismatch",
            )
            .into(),
        );
    }

    println!(
        "Partial fill accounting: PASSED",
    );

    let cancel = CancelPlan::prepare(
        &maker.claims,
        &maker.registry,
        &maker.reports,
        WIRE_ID,
        10_000,
    )?;

    let confirmation =
        cancel.confirmation();

    let approved =
        cancel.approve(&confirmation)?;

    let result = cancel_working(
        &maker.paper,
        &mut maker_session,
        &maker.registry,
        &maker.reports,
        CancelJournals {
            submissions: &maker.claims,

            cancellations: &mut maker.cancels,
        },
        &maker_role.risk_order(),
        approved,
    )?;

    if result.outcome
        != PaperWriteOutcome::WriteCompleted
    {
        return Err(
            invalid(
                "cancellation write incomplete",
            )
            .into(),
        );
    }

    result.persistence?;

    if maker.paper.status()?
        .ledger.held_usd_atoms
        != MAKER_PARTIAL_HOLD
    {
        return Err(
            invalid(
                "hold released before confirmation",
            )
            .into(),
        );
    }

    observe(
        &mut maker.paper,
        &mut maker_session,
        &maker.registry,
        &mut maker.reports,
        &maker.claims,
        maker_role,
    )?;

    maker_session.close();

    taker_session.close();

    drop(maker_session);

    drop(taker_session);

    let receipt = completed_receipt(
        &maker,
        &taker,
        &proposal,
    )?;

    write_json(
        &input.state_dir.join(
            "executed.json",
        ),
        &receipt,
    )?;

    println!(
        "Sequence 2 terminal reconciliation: PASSED",
    );

    println!(
        "Buyer settled cash: $6.40",
    );

    println!(
        "Buyer BTC atoms: 4000",
    );

    println!(
        "Buyer remaining hold: $0.00",
    );

    Ok(())
}

pub fn recover(
    input: &LabInput,
) -> LabResult<()> {
    let proposal =
        load_proposal(input, 2)?;

    let next =
        load_proposal(input, 7)?;

    if proposal.proposal_id()
        == next.proposal_id()
    {
        return Err(
            invalid(
                "proposal identity collision",
            )
            .into(),
        );
    }

    let maker_role =
        Role::Maker(&proposal);

    let mut maker = ClientStore::recover(
        &input.state_dir,
        maker_role,
    )?;

    let mut taker = ClientStore::recover(
        &input.state_dir,
        Role::Taker,
    )?;

    let maker_before =
        maker.paper.status()?;

    let taker_before =
        taker.paper.status()?;

    // Idempotent reconciliation of historical
    // execution and terminal evidence.
    reconcile_registered(
        &mut maker.paper,
        &maker.registry,
        &maker.reports,
        WIRE_ID,
        &proposal.approval_id(),
        report_clock(),
    )?;

    reconcile_registered(
        &mut taker.paper,
        &taker.registry,
        &taker.reports,
        WIRE_ID,
        &Role::Taker.approval_id(),
        report_clock(),
    )?;

    if maker.paper.status()? != maker_before
        || taker.paper.status()? != taker_before
    {
        return Err(
            invalid(
                "historical evidence changed risk state",
            )
            .into(),
        );
    }

    let recovered = completed_receipt(
        &maker,
        &taker,
        &proposal,
    )?;

    let original: Value =
        serde_json::from_str(
            &fs::read_to_string(
                input.state_dir.join(
                    "executed.json",
                ),
            )?,
        )?;

    if recovered != original {
        return Err(
            invalid(
                "recovered receipt mismatch",
            )
            .into(),
        );
    }

    let mut maker_session = connect(
        input.endpoint,
        &maker.ids,
        Some(
            maker.reports.checkpoint(),
        ),
        input.tokens[0],
    )?;

    let mut taker_session = connect(
        input.endpoint,
        &taker.ids,
        Some(
            taker.reports.checkpoint(),
        ),
        input.tokens[1],
    )?;

    require_ready(
        &maker_session,
        WIRE_ID,
    )?;

    require_ready(
        &taker_session,
        WIRE_ID,
    )?;

    if maker_session.checkpoint()
        != maker.reports.checkpoint()
        || taker_session.checkpoint()
            != taker.reports.checkpoint()
    {
        return Err(
            invalid(
                "recovered checkpoint mismatch",
            )
            .into(),
        );
    }

    maker_session.close();

    taker_session.close();

    drop(maker_session);

    drop(taker_session);

    println!(
        "Duplicate reconciliation: PASSED",
    );

    println!(
        "Independent recovery receipt: PASSED",
    );

    write_json(
        &input.state_dir.join(
            "recovered.json",
        ),
        &recovered,
    )?;

    // Allocate a distinct order identity for the next
    // candidate, but do not create any send claim.
    let next_wire =
        register_next(
            &mut maker,
            &next,
        )?;

    if next_wire != 2 {
        return Err(
            invalid(
                "unexpected next client order ID",
            )
            .into(),
        );
    }

    let now =
        unix_millis()? / 1_000;

    let scope =
        maker.ids.scope().clone();

    let market =
        independent_market(
            &scope,
            102,
            now,
        )?;

    let decision =
        review_registered_day(
            &mut maker.paper,
            &maker.registry,
            &maker.reports,
            &next,
            market,
            ReplayReview {
                expected_scope: &scope,

                wire_client_id: next_wire,

                expected_symbol_id: SYMBOL_ID,

                replay_now_ns:
                    next.created_at_ns(),

                wall_now_seconds: now,

                clock: report_clock(),

                max_fee_usd_atoms: MAKER_FEE,
            },
        );

    match decision {
        Err(DiracError::Integration(
            IntegrationError::Paper(
                PaperError::Risk(
                    Reject::InsufficientUsd,
                ),
            ),
        )) => {}

        Err(DiracError::Paper(
            PaperError::Risk(
                Reject::InsufficientUsd,
            ),
        )) => {}

        other => {
            return Err(
                std::io::Error::other(
                    format!(
                        "unexpected sequence 7 decision: {other:?}",
                    ),
                )
                .into(),
            );
        }
    }

    if maker.claims.is_claimed(next_wire)
        || maker.claims.len() != 1
        || maker.paper.approval(
            &next.approval_id(),
        )?
        .is_some()
        || maker.paper.status()? != maker_before
    {
        return Err(
            invalid(
                "rejected proposal changed risk or execution state",
            )
            .into(),
        );
    }

    let rejection = json!({
        "source_sequence": 7,

        "proposal_id":
            next.proposal_id(),

        "origin_proposal_id":
            next.origin_id(),

        "client_order_id":
            next.client_order_id(),

        "wire_client_id":
            next_wire,

        "risk_decision":
            "rejected",

        "reason":
            "InsufficientUsd",

        "available_usd_atoms":
            maker_before.ledger
                .available_usd_atoms
                .to_string(),

        "send_claim_created":
            false,

        "submission_transmitted":
            false,

        "risk_state_unchanged":
            true,

        "submission_claim_count":
            maker.claims.len(),
    });

    write_json(
        &input.state_dir.join(
            "sequence-7-decision.json",
        ),
        &rejection,
    )?;

    println!(
        "Sequence 7 fresh review: REJECTED",
    );

    println!(
        "Reason: InsufficientUsd",
    );

    println!(
        "Rejected proposal transmission: NONE",
    );

    println!(
        "DIRAC RISK INTEGRATION PASSED",
    );

    Ok(())
}

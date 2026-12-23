//! Risk-controlled paper order transmission.

use pauli_planck::{
    OrderRegistry, PaperClaims, PaperSubmissionResult, PaperWriteOutcome, PlanckError,
    ReportJournal, TcpSession,
};

use riskrt_crypto::ledger::durable::paper::{PaperCoordinator, PaperExecutionPermit};

use crate::consume_registered;

use super::clock::{deadline_ms, unix_millis, verify_deadlines};

use super::{ApprovedRiskSend, GateError, GateResult, load_reserved};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskSendDisposition {
    /// TCP write completed. This is not venue acceptance.
    WriteCompleted,

    /// Pauli recorded that transmission did not occur.
    ///
    /// The consumed risk reservation is still retained.
    NotSent,

    /// Transport may have received some or all bytes.
    Uncertain,

    /// The transport result could not be durably recorded.
    OutcomePersistenceFailed,

    /// Risk was consumed, but Pauli rejected the send
    /// operation or encountered an error beforehand.
    PauliError,
}

#[derive(Debug)]
pub struct RiskSendReceipt {
    pub permit: PaperExecutionPermit,

    pub submission: Result<PaperSubmissionResult, PlanckError>,
}

impl RiskSendReceipt {
    pub fn disposition(&self) -> RiskSendDisposition {
        let result = match &self.submission {
            Ok(result) => result,

            Err(_) => return RiskSendDisposition::PauliError,
        };

        if result.persistence.is_err() {
            return RiskSendDisposition::OutcomePersistenceFailed;
        }

        match result.outcome {
            PaperWriteOutcome::WriteCompleted => RiskSendDisposition::WriteCompleted,

            PaperWriteOutcome::NotSent => RiskSendDisposition::NotSent,

            PaperWriteOutcome::Uncertain => RiskSendDisposition::Uncertain,
        }
    }
}

/// Submit one risk-authorized paper order.
///
/// Once consumption succeeds, every subsequent outcome
/// retains the consumed reservation until independently
/// established terminal evidence is reconciled.
///
/// No automatic retry or release is performed.
pub fn send_risk_gated(
    paper: &mut PaperCoordinator,
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    claims: &mut PaperClaims,
    approved: ApprovedRiskSend,
) -> GateResult<RiskSendReceipt> {
    let approval = load_reserved(paper, registry, reports, &approved.order)?;

    if approval.admission.intent != approved.intent {
        return Err(GateError::ConfirmationMismatch);
    }

    let risk_deadline = deadline_ms(approval.admission.expires_at)?;

    if risk_deadline != approved.risk_deadline_ms {
        return Err(GateError::DeadlineMismatch);
    }

    if approved.plan.wire_client_id() != approved.order.wire_client_id {
        return Err(GateError::ConfirmationMismatch);
    }

    if approved.report_boundary != reports.checkpoint().next_report().get() {
        return Err(GateError::StaleReportBoundary);
    }

    if !session.is_open() {
        return Err(GateError::InvalidState("TCP session is closed"));
    }

    if !session.replay_complete() {
        return Err(GateError::InvalidState("venue replay is incomplete"));
    }

    if session.checkpoint() != reports.checkpoint() {
        return Err(GateError::InvalidState(
            "session report checkpoint mismatch",
        ));
    }

    registry.ensure_healthy()?;
    reports.ensure_healthy()?;
    claims.ensure_healthy()?;

    let wire_id = approved.order.wire_client_id;

    if claims.is_claimed(wire_id)
        || wire_id <= claims.highest_claimed_id()
        || wire_id <= session.venue_high_water()
    {
        return Err(GateError::SubmissionAlreadyClaimed);
    }

    if session.venue_high_water() > claims.highest_claimed_id() {
        return Err(GateError::InvalidState(
            "unexplained venue client ID high-water mark",
        ));
    }

    let now_ms = unix_millis()?;

    verify_deadlines(now_ms, approved.plan.expires_ms(), risk_deadline)?;

    // Critical boundary:
    //
    // No call to Pauli's submission method occurs until
    // the risk coordinator has persisted consumption.
    let permit = consume_registered(
        paper,
        registry,
        reports,
        wire_id,
        &approved.intent,
        approved.order.clock,
        now_ms / 1_000,
    )?;

    // Pauli independently persists its send claim and
    // checks the plan expiry immediately before writing.
    //
    // Because the plan expires no later than the risk
    // approval, that check also bounds the risk deadline.
    let submission = session.submit_paper(registry, reports, claims, approved.plan);

    Ok(RiskSendReceipt { permit, submission })
}

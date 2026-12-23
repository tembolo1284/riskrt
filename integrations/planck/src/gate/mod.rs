//! Risk-controlled Planck paper execution.
//!
//! This module coordinates local risk approval consumption,
//! supervised transmission, durable report observation and
//! cancellation.
//!
//! It does not authorize live trading.

mod cancel;
mod clock;
mod observe;
mod plan;
mod submit;

use std::fmt;

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{
    OrderRegistry, PaperClaims, PaperWriteOutcome, PlanckError, ReconciledBook, ReportJournal,
    TcpSession,
};

use riskrt_crypto::ledger::durable::paper::{PaperApproval, PaperCoordinator, PaperError};

use crate::{IntegrationError, ReportClock, risk_scope, verify_intent};

pub use cancel::{CancelJournals, cancel_working};

pub use clock::unix_millis;

pub use observe::{ObservationReceipt, receive_and_reconcile};

pub use plan::{ApprovedRiskSend, PreparedRiskSend, prepare_risk_send};

pub use submit::{RiskSendDisposition, RiskSendReceipt, send_risk_gated};

pub type GateResult<T> = Result<T, GateError>;

#[derive(Debug)]
pub enum GateError {
    Integration(IntegrationError),

    Paper(PaperError),

    Planck(PlanckError),

    UnknownApproval,

    ApprovalNotReserved,

    ApprovalNotConsumed,

    ScopeMismatch,

    ApprovalInactive,

    InvalidState(&'static str),

    InvalidLifetime,

    ClockFailure,

    Expired,

    DeadlineMismatch,

    ConfirmationMismatch,

    StaleReportBoundary,

    SubmissionAlreadyClaimed,

    MissingSubmissionClaim,
}

impl fmt::Display for GateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integration(error) => {
                write!(f, "Planck integration: {error}")
            }

            Self::Paper(error) => {
                write!(f, "paper risk: {error}")
            }

            Self::Planck(error) => {
                write!(f, "Planck execution: {error}")
            }

            Self::InvalidState(reason) => {
                write!(f, "invalid execution state: {reason}")
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for GateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Integration(error) => Some(error),

            Self::Paper(error) => Some(error),

            Self::Planck(error) => Some(error),

            _ => None,
        }
    }
}

impl From<IntegrationError> for GateError {
    fn from(error: IntegrationError) -> Self {
        Self::Integration(error)
    }
}

impl From<PaperError> for GateError {
    fn from(error: PaperError) -> Self {
        Self::Paper(error)
    }
}

impl From<PlanckError> for GateError {
    fn from(error: PlanckError) -> Self {
        Self::Planck(error)
    }
}

/// Identity used to correlate a durable risk approval
/// with one registered Planck order.
///
/// This reference is not itself execution authorization.
#[derive(Debug, Clone)]
pub struct RiskOrderRef {
    pub approval_id: String,

    pub wire_client_id: u64,

    pub clock: ReportClock,
}

/// Load an active risk approval and verify its exact
/// correlation with the registered Planck order.
pub(super) fn load_active(
    paper: &PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    order: &RiskOrderRef,
) -> GateResult<PaperApproval> {
    let approval = paper
        .approval(&order.approval_id)?
        .ok_or(GateError::UnknownApproval)?;

    let status = paper.status()?;

    let scope = risk_scope(reports.checkpoint().scope())?;

    if status.ledger.scope != scope || approval.admission.intent.order.scope != scope {
        return Err(GateError::ScopeMismatch);
    }

    registry.ensure_healthy()?;

    reports.ensure_healthy()?;

    let book = ReconciledBook::rebuild(registry, reports)?;

    verify_intent(
        &book,
        order.wire_client_id,
        &approval.admission.intent,
        order.clock,
    )?;

    if status.ledger.active_order_id.as_deref()
        != Some(approval.admission.intent.order.client_order_id.as_str())
    {
        return Err(GateError::ApprovalInactive);
    }

    if status.ledger.active_hold.is_none() {
        return Err(GateError::ApprovalInactive);
    }

    Ok(approval)
}

/// Require an unconsumed reservation suitable for
/// preparing or transmitting a new paper order.
pub(super) fn load_reserved(
    paper: &PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    order: &RiskOrderRef,
) -> GateResult<PaperApproval> {
    let approval = load_active(paper, registry, reports, order)?;

    if !approval.is_reserved() {
        return Err(GateError::ApprovalNotReserved);
    }

    let status = paper.status()?;

    if status.halt_reason.is_some() || status.ledger.reconciliation_required {
        return Err(GateError::InvalidState("risk reconciliation required"));
    }

    let book = ReconciledBook::rebuild(registry, reports)?;

    let registered = book
        .get(order.wire_client_id)
        .ok_or(GateError::InvalidState("registered order missing"))?;

    if registered.status() != OrderStatus::Created {
        return Err(GateError::InvalidState("order already has venue evidence"));
    }

    Ok(approval)
}

/// Require an existing consumed approval.
///
/// A risk halt blocks new order admission and submission,
/// but does not automatically block observation or
/// cancellation of an already working order.
pub(super) fn load_consumed(
    paper: &PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    order: &RiskOrderRef,
) -> GateResult<PaperApproval> {
    let approval = load_active(paper, registry, reports, order)?;

    if !approval.is_consumed() {
        return Err(GateError::ApprovalNotConsumed);
    }

    Ok(approval)
}

/// Require a healthy TCP session with completed replay.
///
/// This is necessary before transmitting a new order
/// or cancellation request.
pub(super) fn require_session_ready(
    session: &TcpSession<'_>,
    reports: &ReportJournal,
) -> GateResult<()> {
    reports.ensure_healthy()?;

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

    Ok(())
}

/// Require an original durable submission claim.
///
/// An uncertain or not-yet-recorded transport outcome
/// does not establish non-submission.
pub(super) fn require_send_claim(claims: &PaperClaims, wire_client_id: u64) -> GateResult<()> {
    claims.ensure_healthy()?;

    if !claims.is_claimed(wire_client_id) {
        return Err(GateError::MissingSubmissionClaim);
    }

    if claims.write_outcome(wire_client_id) == Some(PaperWriteOutcome::NotSent) {
        return Err(GateError::InvalidState(
            "submission claim records no transmission",
        ));
    }

    Ok(())
}

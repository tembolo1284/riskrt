//! Risk-aware supervised cancellation.
//!
//! Cancellation can reduce outstanding exposure and
//! therefore does not require a new risk reservation.
//!
//! No reservation is released until terminal venue
//! evidence is durably reconciled.

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{
    ApprovedCancelPlan, CancelClaims, OrderRegistry, PaperCancelResult, PaperClaims,
    ReconciledBook, ReportJournal, TcpSession,
};

use riskrt_crypto::ledger::durable::paper::PaperCoordinator;

use super::{
    GateError, GateResult, RiskOrderRef, load_consumed, require_send_claim, require_session_ready,
};

/// Separate durable journals for the original order
/// transmission and subsequent cancellation.
pub struct CancelJournals<'a> {
    pub submissions: &'a PaperClaims,

    pub cancellations: &'a mut CancelClaims,
}

/// Transmit one explicitly authorized cancellation
/// for a risk-correlated working paper order.
pub fn cancel_working(
    paper: &PaperCoordinator,
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    journals: CancelJournals<'_>,
    order: &RiskOrderRef,
    approved: ApprovedCancelPlan,
) -> GateResult<PaperCancelResult> {
    require_session_ready(session, reports)?;

    load_consumed(paper, registry, reports, order)?;

    require_send_claim(journals.submissions, order.wire_client_id)?;

    journals.cancellations.ensure_healthy()?;

    if approved.wire_client_id() != order.wire_client_id {
        return Err(GateError::ConfirmationMismatch);
    }

    let book = ReconciledBook::rebuild(registry, reports)?;

    let working = book
        .get(order.wire_client_id)
        .ok_or(GateError::InvalidState("registered order missing"))?;

    if !matches!(
        working.status(),
        OrderStatus::Working | OrderStatus::PartiallyFilled
    ) {
        return Err(GateError::InvalidState(
            "order is not working or partially filled",
        ));
    }

    if working.venue_order_id() != Some(approved.venue_order_id()) {
        return Err(GateError::ConfirmationMismatch);
    }

    if journals.cancellations.is_claimed(approved.venue_order_id()) {
        return Err(GateError::InvalidState(
            "venue cancellation already claimed",
        ));
    }

    // Pauli independently validates the cancellation
    // authorization and durably records its send claim.
    let result = session.cancel_paper(
        registry,
        reports,
        journals.submissions,
        journals.cancellations,
        approved,
    )?;

    // Transmission does not establish cancellation.
    //
    // The risk reservation remains active until a
    // terminal venue report is durably reconciled.
    Ok(result)
}

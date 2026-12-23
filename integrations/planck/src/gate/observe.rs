//! Durable venue report observation and risk reconciliation.

use pauli_planck::{OrderRegistry, PaperClaims, ReportJournal, TcpSession};

use planck_wire::VenueMessage;

use riskrt_crypto::ledger::durable::paper::PaperCoordinator;

use crate::{ReconciliationReceipt, reconcile_registered};

use super::{GateResult, RiskOrderRef, load_consumed, require_send_claim};

/// Result of observing one venue message and applying
/// its durable execution evidence to risk accounting.
pub struct ObservationReceipt {
    pub message: VenueMessage,

    /// Durable report sequence, when this was a
    /// numbered execution report.
    pub report_sequence: Option<u64>,

    pub reconciliation: Option<ReconciliationReceipt>,
}

/// Receive and persist one venue message before applying
/// any corresponding risk accounting changes.
///
/// Replay does not need to be complete. Historical
/// execution reports must also be available for
/// reconciliation.
///
/// A transport failure never releases a reservation.
pub fn receive_and_reconcile(
    paper: &mut PaperCoordinator,
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &mut ReportJournal,
    claims: &PaperClaims,
    order: &RiskOrderRef,
) -> GateResult<ObservationReceipt> {
    load_consumed(paper, registry, reports, order)?;

    require_send_claim(claims, order.wire_client_id)?;

    let observed = session.receive(reports)?;

    // Successful observation alone is insufficient.
    //
    // The report must have been durably persisted
    // before it can affect risk accounting.
    let report_sequence = observed.persistence?;

    let reconciliation = if report_sequence.is_some() {
        match reconcile_registered(
            paper,
            registry,
            reports,
            order.wire_client_id,
            &order.approval_id,
            order.clock,
        ) {
            Ok(receipt) => Some(receipt),

            Err(error) => {
                session.close();

                return Err(error.into());
            }
        }
    } else {
        // Unnumbered control messages do not alter
        // portfolio balances or reservations.
        None
    };

    Ok(ObservationReceipt {
        message: observed.message,
        report_sequence,
        reconciliation,
    })
}

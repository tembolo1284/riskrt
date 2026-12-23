//! Admission and approval consumption for exact,
//! durably registered Planck paper orders.

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{OrderRegistry, ReconciledBook, ReportJournal};

use riskrt_crypto::ledger::durable::paper::{
    AdmissionCommand, MarketEvidence, PaperAdmission, PaperCoordinator, PaperExecutionPermit,
    PaperIntent,
};

use crate::{IntegrationError as Error, OrderCorrelation, ReportClock, bind_intent, verify_intent};

type Result<T> = std::result::Result<T, Error>;

/// Assess and reserve resources for a registered order
/// whose venue disposition has not yet been observed.
///
/// Registration alone does not establish that the
/// order was never transmitted. The execution
/// orchestrator must additionally enforce its durable
/// send-claim and session-recovery requirements.
pub fn admit_registered(
    paper: &mut PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    wire_client_id: u64,
    correlation: OrderCorrelation,
    market: MarketEvidence,
    now: u64,
) -> Result<PaperAdmission> {
    let book = ReconciledBook::rebuild(registry, reports)?;

    let order = book.get(wire_client_id).ok_or(Error::UnknownOrder)?;

    if order.status() != OrderStatus::Created {
        return Err(Error::AlreadyObserved);
    }

    let intent = bind_intent(&book, wire_client_id, correlation)?;

    if paper.status()?.ledger.scope != intent.order.scope {
        return Err(Error::InvalidScope);
    }

    let command = AdmissionCommand {
        intent,

        market,

        now,
    };

    Ok(paper.admit(command)?)
}

/// Consume the approval only when the current durable
/// order registration still matches the exact admitted
/// risk intent.
///
/// This function performs no submission and does not
/// replace Pauli's separate approved paper plan or
/// durable one-send claim.
pub fn consume_registered(
    paper: &mut PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    wire_client_id: u64,
    intent: &PaperIntent,
    clock: ReportClock,
    now: u64,
) -> Result<PaperExecutionPermit> {
    let book = ReconciledBook::rebuild(registry, reports)?;

    verify_intent(&book, wire_client_id, intent, clock)?;

    let order = book.get(wire_client_id).ok_or(Error::UnknownOrder)?;

    if order.status() != OrderStatus::Created {
        return Err(Error::AlreadyObserved);
    }

    Ok(paper.consume(intent.clone(), now)?)
}

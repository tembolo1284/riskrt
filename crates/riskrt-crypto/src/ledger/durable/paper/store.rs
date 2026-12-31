//! Durable unified paper trading coordinator.
//!
//! Every successful state transition is persisted before
//! publication. Approval issuance and reservation are
//! represented by the same Admit event.

use std::path::Path;

use super::super::super::{
    FillReceipt, LedgerFill, LedgerScope, LedgerTerminalEvidence, TerminalReceipt,
};

use super::super::journal::FrameJournal;

use super::super::{DurableLedgerError, HaltReason};

use super::codec::{decode, encode};
use super::event::PaperEvent;
use super::state::PaperState;

use super::{
    AdmissionCommand, PAPER_JOURNAL_MAGIC, PaperAdmission, PaperApproval, PaperError,
    PaperExecutionPermit, PaperGenesis, PaperIntent, PaperStatus,
};

type Result<T> = std::result::Result<T, PaperError>;

#[derive(Debug)]
pub struct PaperCoordinator {
    journal: FrameJournal,

    state: PaperState,
}

impl PaperCoordinator {
    pub fn create(path: impl AsRef<Path>, genesis: PaperGenesis) -> Result<Self> {
        let state = PaperState::new(genesis.clone())?;

        let mut coordinator = Self {
            journal: FrameJournal::create(path.as_ref(), PAPER_JOURNAL_MAGIC)?,

            state,
        };

        coordinator.append(PaperEvent::Genesis(Box::new(genesis)))?;

        Ok(coordinator)
    }

    pub fn recover(path: impl AsRef<Path>, expected_scope: &LedgerScope) -> Result<Self> {
        let mut journal = FrameJournal::open(path.as_ref(), true, PAPER_JOURNAL_MAGIC)?;

        let state = replay(&mut journal)?;

        if state.ledger.scope() != expected_scope {
            return Err(PaperError::ScopeMismatch);
        }

        Ok(Self { journal, state })
    }

    pub fn last_sequence(&self) -> u64 {
        self.journal.last_sequence()
    }

    pub fn is_poisoned(&self) -> bool {
        self.journal.is_poisoned()
    }

    pub fn status(&self) -> Result<PaperStatus> {
        self.ensure_ready()?;

        self.state.status(self.last_sequence())
    }

    pub fn approval(&self, approval_id: &str) -> Result<Option<PaperApproval>> {
        self.ensure_ready()?;

        Ok(self.state.approvals.get(approval_id).cloned())
    }

    pub fn admit(&mut self, command: AdmissionCommand) -> Result<PaperAdmission> {
        let event = PaperEvent::Admit(Box::new(command.clone()));

        self.transact(event, Some(HaltReason::ReservationConflict), move |state| {
            state.admit(command)
        })
    }

    pub fn consume(&mut self, intent: PaperIntent, at: u64) -> Result<PaperExecutionPermit> {
        let event = PaperEvent::Consume {
            intent: Box::new(intent.clone()),

            at,
        };

        self.transact(event, None, move |state| state.consume(intent, at))
    }

    pub fn apply_fill(&mut self, fill: LedgerFill) -> Result<FillReceipt> {
        let event = PaperEvent::Fill(Box::new(fill.clone()));

        self.transact(event, Some(HaltReason::FillRejected), move |state| {
            state.apply_fill(fill)
        })
    }

    pub fn reconcile_terminal(
        &mut self,
        evidence: LedgerTerminalEvidence,
    ) -> Result<TerminalReceipt> {
        let event = PaperEvent::Terminal(Box::new(evidence.clone()));

        self.transact(event, Some(HaltReason::TerminalRejected), move |state| {
            state.reconcile_terminal(evidence)
        })
    }

    /// Return previously booked execution evidence in
    /// original accounting application order.
    ///
    /// This is a read-only recovery interface. Historical
    /// evidence must not be interpreted as permission
    /// to submit another order.
    pub fn recorded_fills(&self, client_order_id: &str) -> Result<Vec<LedgerFill>> {
        self.ensure_ready()?;

        let mut fills: Vec<(u64, LedgerFill)> = self
            .state
            .ledger
            .fills
            .values()
            .filter(|(fill, _)| fill.client_order_id == client_order_id)
            .map(|(fill, receipt)| (receipt.version, fill.clone()))
            .collect();

        fills.sort_unstable_by_key(|(version, _)| *version);

        Ok(fills.into_iter().map(|(_, fill)| fill).collect())
    }

    /// Durably require reconciliation after an external
    /// execution adapter detects inconsistent evidence.
    ///
    /// Existing reservations remain active.
    /// No automatic halt-clear operation is provided.
    pub fn require_reconciliation(&mut self, reason: HaltReason) -> Result<()> {
        self.ensure_ready()?;

        self.persist_halt(reason)
    }

    fn ensure_ready(&self) -> Result<()> {
        if self.journal.is_poisoned() {
            return Err(DurableLedgerError::Poisoned.into());
        }

        Ok(())
    }

    fn append(&mut self, event: PaperEvent) -> Result<u64> {
        let sequence = self.journal.next_sequence();

        let payload = match encode(sequence, &event) {
            Ok(payload) => payload,

            Err(error) => {
                self.journal.poison();

                return Err(error.into());
            }
        };

        Ok(self.journal.append(&payload)?)
    }

    fn persist_halt(&mut self, reason: HaltReason) -> Result<()> {
        if self.state.halt_reason.is_some() {
            return Ok(());
        }

        let mut halted = self.state.clone();

        halted.halt(reason);

        halted.validate()?;

        self.append(PaperEvent::Halt(reason))?;

        self.state = halted;

        Ok(())
    }

    fn invariant_failure<T>(&mut self) -> Result<T> {
        self.journal.poison();

        Err(PaperError::InvariantViolation)
    }

    fn transact<T>(
        &mut self,
        event: PaperEvent,
        rejection_reason: Option<HaltReason>,
        apply: impl FnOnce(&mut PaperState) -> Result<T>,
    ) -> Result<T> {
        self.ensure_ready()?;

        let mut candidate = self.state.clone();

        match apply(&mut candidate) {
            Ok(receipt) => {
                if candidate == self.state {
                    // Exact historical duplicate.
                    return Ok(receipt);
                }

                if let Err(error) = candidate.validate() {
                    if let Some(reason) = rejection_reason {
                        self.persist_halt(reason)?;
                    } else {
                        self.journal.poison();
                    }

                    return Err(error);
                }

                self.append(event)?;

                self.state = candidate;

                Ok(receipt)
            }

            Err(error) => {
                if candidate == self.state {
                    return Err(error);
                }

                let Some(reason) = rejection_reason else {
                    return self.invariant_failure();
                };

                // Rejected evidence may only set the
                // reconciliation halt. Other changes must
                // never be published.
                let mut expected = self.state.clone();

                expected.halt(reason);

                if candidate != expected {
                    return self.invariant_failure();
                }

                self.persist_halt(reason)?;

                Err(error)
            }
        }
    }
}

fn replay(journal: &mut FrameJournal) -> Result<PaperState> {
    let payload = journal
        .read_next()?
        .ok_or(DurableLedgerError::MissingGenesis)?;

    let PaperEvent::Genesis(genesis) = decode(&payload)? else {
        return Err(DurableLedgerError::MissingGenesis.into());
    };

    let mut state =
        PaperState::new(*genesis).map_err(|_| PaperError::SemanticReplay { sequence: 1 })?;

    while let Some(payload) = journal.read_next()? {
        let sequence = journal.last_sequence();

        let event = decode(&payload)?;

        let mut candidate = state.clone();

        event
            .apply(&mut candidate)
            .map_err(|_| PaperError::SemanticReplay { sequence })?;

        // Legitimate duplicate requests never produce
        // additional journal records.
        if candidate == state {
            return Err(PaperError::SemanticReplay { sequence });
        }

        state = candidate;
    }

    state.validate()?;

    Ok(state)
}

/// Read-only inspection under a shared journal lock.
pub fn inspect_paper(path: impl AsRef<Path>) -> Result<PaperStatus> {
    let mut journal = FrameJournal::open(path.as_ref(), false, PAPER_JOURNAL_MAGIC)?;

    let state = replay(&mut journal)?;

    state.status(journal.last_sequence())
}

#[cfg(unix)]
pub mod portfolio;

#[cfg(unix)]
pub mod equity;

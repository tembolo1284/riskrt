//! Durable paper portfolio transaction coordinator.
//!
//! This coordinator owns the paper accounting journal only.
//! The separate risk approval journal is not yet part of
//! this transaction boundary.

use std::path::Path;

use super::super::{
    FillReceipt, LedgerError, LedgerFill, LedgerOrder, LedgerScope, LedgerTerminalEvidence,
    LedgerView, ReserveReceipt, SpotLedger, TerminalReceipt,
};

use super::event::{HaltReason, LedgerEvent, LedgerGenesis};

use super::journal::LedgerJournal;

use super::DurableLedgerError as Error;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerInspection {
    pub last_sequence: u64,

    pub view: LedgerView,

    pub halt_reason: Option<HaltReason>,
}

#[derive(Debug)]
pub struct DurableSpotLedger {
    journal: LedgerJournal,

    ledger: SpotLedger,

    halt_reason: Option<HaltReason>,
}

impl DurableSpotLedger {
    /// Create a new journal without overwriting an existing
    /// file.
    pub fn create(path: impl AsRef<Path>, genesis: LedgerGenesis) -> Result<Self> {
        // Validate opening state before creating a file.
        let ledger = genesis.build()?;

        // Validate that the opening view is representable.
        ledger.view()?;

        let mut journal = LedgerJournal::create(path.as_ref())?;

        journal.append(LedgerEvent::Genesis(genesis))?;

        Ok(Self {
            journal,
            ledger,
            halt_reason: None,
        })
    }

    /// Recover the ledger under exclusive journal ownership.
    ///
    /// The caller supplies the expected account scope so that
    /// an unrelated journal cannot accidentally be adopted.
    pub fn recover(path: impl AsRef<Path>, expected_scope: &LedgerScope) -> Result<Self> {
        let mut journal = LedgerJournal::open(path.as_ref(), true)?;

        let (ledger, halt_reason) = replay(&mut journal)?;

        if ledger.scope() != expected_scope {
            return Err(Error::ScopeMismatch);
        }

        Ok(Self {
            journal,
            ledger,
            halt_reason,
        })
    }

    pub fn last_sequence(&self) -> u64 {
        self.journal.last_sequence()
    }

    pub fn is_poisoned(&self) -> bool {
        self.journal.is_poisoned()
    }

    pub fn halt_reason(&self) -> Option<HaltReason> {
        self.halt_reason
    }

    pub fn view(&self) -> Result<LedgerView> {
        self.ensure_ready()?;

        Ok(self.ledger.view()?)
    }

    pub fn status(&self) -> Result<LedgerInspection> {
        Ok(LedgerInspection {
            last_sequence: self.last_sequence(),
            view: self.view()?,
            halt_reason: self.halt_reason,
        })
    }

    pub fn reserve(&mut self, order: LedgerOrder) -> Result<ReserveReceipt> {
        let event = LedgerEvent::Reserve(order.clone());

        self.transact(event, HaltReason::ReservationConflict, move |candidate| {
            candidate.reserve(order)
        })
    }

    pub fn apply_fill(&mut self, fill: LedgerFill) -> Result<FillReceipt> {
        let event = LedgerEvent::Fill(fill.clone());

        self.transact(event, HaltReason::FillRejected, move |candidate| {
            candidate.apply_fill(fill)
        })
    }

    pub fn reconcile_terminal(
        &mut self,
        evidence: LedgerTerminalEvidence,
    ) -> Result<TerminalReceipt> {
        let event = LedgerEvent::Terminal(evidence.clone());

        self.transact(event, HaltReason::TerminalRejected, move |candidate| {
            candidate.reconcile_terminal(evidence)
        })
    }

    fn ensure_ready(&self) -> Result<()> {
        if self.journal.is_poisoned() {
            return Err(Error::Poisoned);
        }

        Ok(())
    }

    fn invariant_failure<T>(&mut self) -> Result<T> {
        self.journal.poison();

        Err(Error::InvariantViolation)
    }

    fn transact<T>(
        &mut self,
        event: LedgerEvent,
        rejection_reason: HaltReason,
        apply: impl FnOnce(&mut SpotLedger) -> std::result::Result<T, LedgerError>,
    ) -> Result<T> {
        self.ensure_ready()?;

        let mut candidate = self.ledger.clone();

        match apply(&mut candidate) {
            Ok(receipt) => {
                // Exact duplicate commands return their
                // historical receipt without another event.
                if candidate == self.ledger {
                    return Ok(receipt);
                }

                let Some(expected_version) = self.ledger.version().checked_add(1) else {
                    return self.invariant_failure();
                };

                if candidate.version() != expected_version {
                    return self.invariant_failure();
                }

                // Successful ordinary events must not
                // independently clear or set the halt latch.
                if candidate.reconciliation_required() != self.ledger.reconciliation_required() {
                    return self.invariant_failure();
                }

                if let Err(error) = candidate.view() {
                    self.journal.poison();

                    return Err(error.into());
                }

                // Persist before publishing.
                self.journal.append(event)?;

                self.ledger = candidate;

                Ok(receipt)
            }

            Err(error) => {
                if candidate == self.ledger {
                    return Err(error.into());
                }

                // The only permitted mutation on a rejected
                // command is setting the reconciliation latch.
                let mut halted = self.ledger.clone();

                halted.reconciliation_required = true;

                if self.ledger.reconciliation_required() || candidate != halted {
                    return self.invariant_failure();
                }

                // Persist the halt even though the original
                // accounting operation was unsuccessful.
                self.journal.append(LedgerEvent::Halt(rejection_reason))?;

                self.ledger = halted;

                self.halt_reason = Some(rejection_reason);

                Err(error.into())
            }
        }
    }
}

fn replay(journal: &mut LedgerJournal) -> Result<(SpotLedger, Option<HaltReason>)> {
    let first = journal.read_next()?.ok_or(Error::MissingGenesis)?;

    let LedgerEvent::Genesis(genesis) = first.event else {
        return Err(Error::MissingGenesis);
    };

    let mut ledger = genesis.build().map_err(|_| Error::SemanticReplay {
        sequence: first.sequence,
    })?;

    ledger.view().map_err(|_| Error::SemanticReplay {
        sequence: first.sequence,
    })?;

    let mut halt_reason = None;

    while let Some(record) = journal.read_next()? {
        let sequence = record.sequence;

        let semantic_error = || Error::SemanticReplay { sequence };

        let previous_version = ledger.version();

        let previous_halt = ledger.reconciliation_required();

        match record.event {
            LedgerEvent::Genesis(_) => {
                return Err(Error::UnexpectedGenesis);
            }

            LedgerEvent::Halt(reason) => {
                if previous_halt || halt_reason.is_some() {
                    return Err(semantic_error());
                }

                ledger.reconciliation_required = true;

                halt_reason = Some(reason);

                if ledger.version() != previous_version {
                    return Err(semantic_error());
                }

                continue;
            }

            LedgerEvent::Reserve(order) => {
                ledger.reserve(order).map_err(|_| semantic_error())?;
            }

            LedgerEvent::Fill(fill) => {
                ledger.apply_fill(fill).map_err(|_| semantic_error())?;
            }

            LedgerEvent::Terminal(evidence) => {
                ledger
                    .reconcile_terminal(evidence)
                    .map_err(|_| semantic_error())?;
            }
        }

        let expected_version = previous_version.checked_add(1).ok_or_else(semantic_error)?;

        // A duplicated event in persistent storage is not
        // canonical. Legitimate duplicate submissions are
        // handled without appending another journal event.
        if ledger.version() != expected_version || ledger.reconciliation_required() != previous_halt
        {
            return Err(semantic_error());
        }

        ledger.view().map_err(|_| semantic_error())?;
    }

    Ok((ledger, halt_reason))
}

/// Inspect a journal without changing its contents.
///
/// The shared lock is held during structural and semantic
/// replay, then released before returning.
pub fn inspect_ledger(path: impl AsRef<Path>) -> Result<LedgerInspection> {
    let mut journal = LedgerJournal::open(path.as_ref(), false)?;

    let (ledger, halt_reason) = replay(&mut journal)?;

    Ok(LedgerInspection {
        last_sequence: journal.last_sequence(),
        view: ledger.view()?,
        halt_reason,
    })
}

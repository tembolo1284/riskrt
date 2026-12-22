//! Persistent paper portfolio events.
//!
//! Genesis establishes the immutable ledger scope and opening
//! balances. Subsequent events describe accounting transitions.
//!
//! Derived balances are reconstructed through semantic replay,
//! rather than treated as independently authoritative records.

use std::collections::BTreeMap;

use crate::{Asset, Units};

use super::super::{
    LedgerError, LedgerFill, LedgerOrder, LedgerScope, LedgerTerminalEvidence, SpotLedger,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerGenesis {
    pub scope: LedgerScope,

    /// Total settled opening USD, at ledger USD scale.
    pub cash_usd_atoms: u128,

    /// Immutable product metadata for this journal.
    pub products: BTreeMap<Asset, Units>,

    /// Opening inventory in product-specific base atoms.
    pub balances: BTreeMap<Asset, u128>,

    /// Maximum retained entries in each ledger history.
    pub history_capacity: usize,
}

impl LedgerGenesis {
    pub fn build(&self) -> Result<SpotLedger, LedgerError> {
        SpotLedger::new(
            self.scope.clone(),
            self.cash_usd_atoms,
            self.products.clone(),
            self.balances.clone(),
            self.history_capacity,
        )
    }
}

/// The first reason the ledger required reconciliation.
///
/// Raw rejected evidence is deliberately not persisted here.
/// Admission remains blocked until an independently designed
/// reconciliation workflow establishes a safe replacement state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HaltReason {
    ReservationConflict,

    FillRejected,

    TerminalRejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LedgerEvent {
    Genesis(LedgerGenesis),

    Reserve(LedgerOrder),

    Fill(LedgerFill),

    Terminal(LedgerTerminalEvidence),

    Halt(HaltReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LedgerRecord {
    pub sequence: u64,

    pub event: LedgerEvent,
}

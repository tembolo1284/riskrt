//! Paper trading admission and execution contracts.

use std::collections::BTreeMap;

use crate::{Assessment, Asset, Policy, Units};

use super::super::super::{LedgerOrder, LedgerTerminalEvidence, LedgerView, ReserveReceipt};

use super::super::{HaltReason, LedgerGenesis};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperGenesis {
    pub ledger: LedgerGenesis,

    /// Immutable policy for this initial journal version.
    pub policy: Policy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketMark {
    pub units: Units,

    pub ticks: u64,

    pub observed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketEvidence {
    pub venue: String,

    /// Monotonically increasing source sequence.
    pub sequence: u64,

    /// Collector assertion that the evidence is complete
    /// and that there is no unresolved sequence gap.
    pub complete: bool,

    pub marks: BTreeMap<Asset, MarketMark>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperIntent {
    pub order: LedgerOrder,

    pub proposal_id: String,

    pub leg_id: String,

    pub requested_expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionCommand {
    pub intent: PaperIntent,

    pub market: MarketEvidence,

    pub now: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperAdmission {
    pub intent: PaperIntent,

    pub assessment: Assessment,

    pub reservation: ReserveReceipt,

    /// Exclusive expiry.
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperApproval {
    pub admission: PaperAdmission,

    pub admitted_market: MarketEvidence,

    pub consumed_at: Option<u64>,

    pub latest_fill_at: Option<u64>,

    pub terminal: Option<LedgerTerminalEvidence>,
}

impl PaperApproval {
    pub fn is_reserved(&self) -> bool {
        self.consumed_at.is_none() && self.terminal.is_none()
    }

    pub fn is_consumed(&self) -> bool {
        self.consumed_at.is_some() && self.terminal.is_none()
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal.is_some()
    }
}

/// Result of successfully consuming a paper approval.
///
/// This is a local orchestration receipt, not a signed
/// or remotely authenticated execution authorization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperExecutionPermit {
    pub admission: PaperAdmission,

    pub consumed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperStatus {
    pub last_sequence: u64,

    pub policy_version: u64,

    pub last_market_sequence: u64,

    pub last_event_at: u64,

    pub approval_count: usize,

    pub halt_reason: Option<HaltReason>,

    pub ledger: LedgerView,
}

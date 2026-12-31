//! Unified paper trading risk and portfolio coordinator.
//!
//! Approval issuance and accounting reservation share one
//! durable transaction boundary.
//!
//! This is a separate paper-only admission authority. It
//! does not issue live Coinbase execution approvals.

mod admission;
mod codec;
mod event;
mod evidence;
mod market;
mod model;
mod state;
mod store;

pub mod bridge;

use std::fmt;

use crate::Reject;

use super::super::LedgerError;
use super::DurableLedgerError;

pub use model::{
    AdmissionCommand, MarketEvidence, MarketMark, PaperAdmission, PaperApproval,
    PaperExecutionPermit, PaperGenesis, PaperIntent, PaperStatus,
};

pub use store::{PaperCoordinator, inspect_paper};

pub const PAPER_JOURNAL_MAGIC: &[u8; 8] = b"RRTP0001";

#[derive(Debug)]
pub enum PaperError {
    Durable(DurableLedgerError),

    Ledger(LedgerError),

    Risk(Reject),

    InvalidGenesis,

    InvalidIntent,

    InvalidMarket,

    MarketRegression,

    ClockRegression,

    Busy,

    Halted,

    Expired,

    FeeBudgetMismatch,

    DuplicateIdentity,

    UnknownApproval,

    IntentMismatch,

    AlreadyConsumed,

    AlreadyTerminal,

    NotConsumed,

    InvalidEvidence,

    ScopeMismatch,

    ArithmeticOverflow,

    InvariantViolation,

    SemanticReplay { sequence: u64 },
}

impl fmt::Display for PaperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Durable(error) => {
                write!(f, "paper journal: {error}")
            }

            Self::Ledger(error) => {
                write!(f, "paper accounting: {error}")
            }

            Self::Risk(error) => {
                write!(f, "paper risk rejection: {error}")
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for PaperError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Durable(error) => Some(error),
            Self::Ledger(error) => Some(error),
            Self::Risk(error) => Some(error),
            _ => None,
        }
    }
}

impl From<DurableLedgerError> for PaperError {
    fn from(error: DurableLedgerError) -> Self {
        Self::Durable(error)
    }
}

impl From<LedgerError> for PaperError {
    fn from(error: LedgerError) -> Self {
        Self::Ledger(error)
    }
}

impl From<Reject> for PaperError {
    fn from(error: Reject) -> Self {
        Self::Risk(error)
    }
}

#[cfg(unix)]
pub use store::{equity, portfolio};

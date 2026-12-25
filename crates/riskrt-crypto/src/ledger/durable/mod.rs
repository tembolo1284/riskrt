//! Durable, event-sourced paper spot portfolio accounting.
//!
//! The journal is authoritative for the local paper ledger.
//! Successful mutations are synchronized to disk before the
//! candidate accounting state becomes visible.
//!
//! This module does not authorize live execution, authenticate
//! venue evidence, or coordinate the separate approval journal.

mod codec;
mod event;
mod frame;
mod journal;
mod replay;

pub mod paper;
#[cfg(unix)]
pub mod reservations;

use std::fmt;
use std::io;

use super::LedgerError;

pub use event::{HaltReason, LedgerGenesis};

pub use replay::{DurableSpotLedger, LedgerInspection, inspect_ledger};

/// Version-one paper portfolio journal format.
pub const LEDGER_JOURNAL_MAGIC: &[u8; 8] = b"RRTL0001";

/// Maximum encoded record size, including its sequence number.
pub const MAX_LEDGER_RECORD_BYTES: usize = 4096;

#[derive(Debug)]
pub enum DurableLedgerError {
    Io(io::Error),

    Ledger(LedgerError),

    UnsupportedPlatform,

    LockBusy,

    BadMagic,

    InvalidLength,

    BadChecksum,

    InvalidEncoding,

    TruncatedFrame,

    MissingGenesis,

    UnexpectedGenesis,

    ScopeMismatch,

    SequenceMismatch { expected: u64, actual: u64 },

    SemanticReplay { sequence: u64 },

    ArithmeticOverflow,

    ExternalModification,

    NotReady,

    ReadOnly,

    Poisoned,

    InvariantViolation,
}

impl fmt::Display for DurableLedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => {
                write!(f, "portfolio journal I/O: {error}")
            }

            Self::Ledger(error) => {
                write!(f, "portfolio ledger: {error}")
            }

            Self::SequenceMismatch { expected, actual } => {
                write!(
                    f,
                    "journal sequence mismatch: \
                     expected {expected}, received {actual}"
                )
            }

            Self::SemanticReplay { sequence } => {
                write!(
                    f,
                    "semantic replay failed at \
                     sequence {sequence}"
                )
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for DurableLedgerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Ledger(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for DurableLedgerError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<LedgerError> for DurableLedgerError {
    fn from(value: LedgerError) -> Self {
        Self::Ledger(value)
    }
}

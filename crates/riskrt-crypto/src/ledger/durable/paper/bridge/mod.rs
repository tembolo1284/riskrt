//! Versioned integration interface for the paper trading
//! risk and portfolio coordinator.
//!
//! Commands may be submitted through the Rust interface
//! or encoded into bounded binary request artifacts.
//!
//! This interface is intended for controlled local paper
//! trading. It is not an authenticated network service
//! or a live execution authorization mechanism.

mod codec;
mod dispatch;
mod model;
mod report;

use std::fmt;
use std::io;

use crate::ledger::durable::DurableLedgerError;

use super::PaperError;

pub use codec::{decode_request, encode_request};

pub use dispatch::execute;

pub use model::{BridgeCommand, BridgePayload, BridgeReply};

pub use report::{render_error, render_reply};

/// Version-one paper command request envelope.
pub const PAPER_REQUEST_MAGIC: &[u8; 8] = b"RRPC0001";

/// Magic, maximum record payload, and frame overhead.
pub const MAX_PAPER_REQUEST_BYTES: usize = crate::ledger::durable::MAX_LEDGER_RECORD_BYTES + 16;

pub const PAPER_RESPONSE_SCHEMA: &str = "riskrt-paper-response-v1";

#[derive(Debug)]
pub enum BridgeError {
    Protocol(&'static str),

    Io(io::Error),

    Framing(DurableLedgerError),

    Paper(PaperError),
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol(message) => {
                write!(f, "paper protocol: {message}")
            }

            Self::Io(error) => {
                write!(f, "paper bridge I/O: {error}")
            }

            Self::Framing(error) => {
                write!(f, "paper request framing: {error}")
            }

            Self::Paper(error) => {
                write!(f, "paper coordinator: {error}")
            }
        }
    }
}

impl std::error::Error for BridgeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),

            Self::Framing(error) => Some(error),

            Self::Paper(error) => Some(error),

            Self::Protocol(_) => None,
        }
    }
}

impl From<io::Error> for BridgeError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<DurableLedgerError> for BridgeError {
    fn from(error: DurableLedgerError) -> Self {
        Self::Framing(error)
    }
}

impl From<PaperError> for BridgeError {
    fn from(error: PaperError) -> Self {
        Self::Paper(error)
    }
}

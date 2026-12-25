//! Paper-only integration between Pauli's durable Planck
//! execution state and riskrt's unified paper coordinator.
//!
//! This crate performs no network transmission.
//!
//! It normalizes registered order instructions, binds
//! immutable execution identities, performs risk admission,
//! and applies reconstructed execution evidence.

#![forbid(unsafe_code)]

mod admission;
mod binding;
mod evidence;

pub mod dirac;
pub mod gate;
#[cfg(unix)]
pub mod package;

use std::fmt;

use pauli_planck::PlanckError;

use riskrt_crypto::ledger::LedgerError;

use riskrt_crypto::ledger::durable::paper::PaperError;

pub use admission::{admit_registered, consume_registered};

pub use binding::{OrderCorrelation, ReportClock, bind_intent, risk_scope, verify_intent};

pub use evidence::{
    NormalizedEvidence, ReconciliationReceipt, normalize_evidence, reconcile_registered,
};

#[derive(Debug)]
pub enum IntegrationError {
    Planck(PlanckError),

    Paper(PaperError),

    Ledger(LedgerError),

    InvalidScope,

    UnsupportedProduct,

    UnsupportedInstruction,

    InvalidIdentity,

    UnknownOrder,

    UnknownApproval,

    AlreadyObserved,

    IntentMismatch,

    InvalidClock,

    InvalidEvidence(&'static str),

    EvidenceRegression,

    MissingTerminalTimestamp,

    ArithmeticOverflow,
}

impl fmt::Display for IntegrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Planck(error) => {
                write!(f, "Pauli Planck: {error}")
            }

            Self::Paper(error) => {
                write!(f, "riskrt paper: {error}")
            }

            Self::Ledger(error) => {
                write!(f, "riskrt accounting: {error}")
            }

            Self::InvalidEvidence(reason) => {
                write!(f, "invalid evidence: {reason}")
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for IntegrationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Planck(error) => Some(error),

            Self::Paper(error) => Some(error),

            Self::Ledger(error) => Some(error),

            _ => None,
        }
    }
}

impl From<PlanckError> for IntegrationError {
    fn from(error: PlanckError) -> Self {
        Self::Planck(error)
    }
}

impl From<PaperError> for IntegrationError {
    fn from(error: PaperError) -> Self {
        Self::Paper(error)
    }
}

impl From<LedgerError> for IntegrationError {
    fn from(error: LedgerError) -> Self {
        Self::Ledger(error)
    }
}

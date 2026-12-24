//! Explicit Dirac proposal ingestion for Planck paper risk.
//!
//! Research reproduction is not risk approval.
//! A legacy post-only instruction must never be silently
//! converted into a Planck DAY limit.

mod proposal;
mod review;

use std::fmt;

use dirac_paper_proposal::HandoffError;
use pauli_planck::PlanckError;
use riskrt_crypto::ledger::durable::paper::PaperError;

use crate::IntegrationError;

pub use proposal::{
    DAY_SCHEMA,
    DayProposal,
    HISTORICAL_DAY_SCHEMA,
    HistoricalDayProposal,
    MAX_DOCUMENT_BYTES,
    MAX_REPLAY_AGE_NS,
    day_proposal_id,
    read_day_proposal,
    read_historical_day_proposal,
};

pub use review::{
    ReplayReview,
    replay_deadline,
    review_registered_day,
};

pub type DiracResult<T> = Result<T, DiracError>;

#[derive(Debug)]
pub enum DiracError {
    InvalidDocument,
    UnsupportedSchema,
    UnsupportedInstruction,
    UnsupportedInstrument,
    InvalidIdentity,
    WrongScope,
    IntentMismatch,
    InvalidClock,
    ReplayNotYetValid,
    ReplayExpired,
    StaleReplayInput,
    ReplayLifetimeTooShort,
    DuplicateProposal,
    Handoff(HandoffError),
    Integration(IntegrationError),
    Paper(PaperError),
    Planck(PlanckError),
}

impl fmt::Display for DiracError {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        match self {
            Self::Handoff(error) => {
                write!(f, "Dirac reproduction: {error}")
            }

            Self::Integration(error) => {
                write!(f, "risk integration: {error}")
            }

            Self::Paper(error) => {
                write!(f, "paper coordinator: {error}")
            }

            Self::Planck(error) => {
                write!(f, "Pauli Planck: {error}")
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for DiracError {
    fn source(
        &self,
    ) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Handoff(error) => Some(error),
            Self::Integration(error) => Some(error),
            Self::Paper(error) => Some(error),
            Self::Planck(error) => Some(error),
            _ => None,
        }
    }
}

impl From<HandoffError> for DiracError {
    fn from(error: HandoffError) -> Self {
        Self::Handoff(error)
    }
}

impl From<IntegrationError> for DiracError {
    fn from(error: IntegrationError) -> Self {
        Self::Integration(error)
    }
}

impl From<PaperError> for DiracError {
    fn from(error: PaperError) -> Self {
        Self::Paper(error)
    }
}

impl From<PlanckError> for DiracError {
    fn from(error: PlanckError) -> Self {
        Self::Planck(error)
    }
}

//! Journaled approval registry and deterministic restart replay.
//!
//! State transitions follow:
//!
//! validate candidate -> append -> sync -> publish.
//!
//! The initial implementation clones the bounded registry
//! before each proposed transition.
//!
//! This favors correctness and recoverability over
//! high-throughput performance.

use std::fmt;
use std::path::Path;

use crate::event::{EventError, RiskEvent};

use crate::journal::{Journal, JournalError};

use crate::registry::ApprovalRegistry;

#[derive(Debug)]
pub enum ReplayError {
    Journal(JournalError),

    Event(EventError),

    MissingGenesis,
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Journal(error) => {
                write!(f, "journal error: {error}")
            }

            Self::Event(error) => {
                write!(f, "event error: {error}")
            }

            Self::MissingGenesis => f.write_str("journal is missing its genesis event"),
        }
    }
}

impl std::error::Error for ReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Journal(error) => Some(error),

            Self::Event(error) => Some(error),

            Self::MissingGenesis => None,
        }
    }
}

impl From<JournalError> for ReplayError {
    fn from(value: JournalError) -> Self {
        Self::Journal(value)
    }
}

impl From<EventError> for ReplayError {
    fn from(value: EventError) -> Self {
        Self::Event(value)
    }
}

/// Durable single-owner registry.
///
/// External consumers receive read-only access to registry
/// state. Mutations must pass through commit.
///
/// One process must exclusively own the underlying journal.
#[derive(Debug)]
pub struct JournaledRegistry {
    registry: ApprovalRegistry,

    journal: Journal,
}

impl JournaledRegistry {
    /// Create a new journal and persist its genesis event.
    ///
    /// Existing journal files are never overwritten.
    pub fn create(
        path: impl AsRef<Path>,
        portfolio_id: impl Into<String>,
        capacity: usize,
    ) -> Result<Self, ReplayError> {
        let capacity = u64::try_from(capacity).map_err(|_| EventError::InvalidCapacity)?;

        let genesis = RiskEvent::Opened {
            portfolio_id: portfolio_id.into(),

            capacity,
        };

        // Validate the configuration before creating the file.

        let registry = genesis.open_registry()?;

        let mut journal = Journal::create(path.as_ref())?;

        journal.append(genesis)?;

        Ok(Self { registry, journal })
    }

    /// Recover the complete registry by replaying its journal.
    ///
    /// Invalid checksums, sequence gaps, incomplete frames
    /// and invalid state transitions cause recovery failure.
    pub fn recover(path: impl AsRef<Path>) -> Result<Self, ReplayError> {
        let mut journal = Journal::open(path.as_ref())?;

        let first = journal.read_next()?.ok_or(ReplayError::MissingGenesis)?;

        let mut registry = first.event.open_registry()?;

        while let Some(record) = journal.read_next()? {
            record.event.apply(&mut registry)?;
        }

        Ok(Self { registry, journal })
    }

    /// Read-only access to the latest published state.
    ///
    /// Following a journal failure, this state is diagnostic
    /// only until the journal has been recovered.
    pub fn registry(&self) -> &ApprovalRegistry {
        &self.registry
    }

    pub fn last_sequence(&self) -> u64 {
        self.journal.last_sequence()
    }

    pub fn is_poisoned(&self) -> bool {
        self.journal.is_poisoned()
    }

    /// Commit a validated lifecycle event durably.
    ///
    /// The registry is cloned into a candidate state.
    /// The event is applied to that candidate using existing
    /// risk and lifecycle validation.
    ///
    /// The candidate is published only after the journal
    /// append and synchronization succeed.
    pub fn commit(&mut self, event: RiskEvent) -> Result<u64, ReplayError> {
        if self.journal.is_poisoned() {
            return Err(JournalError::Poisoned.into());
        }

        let mut candidate = self.registry.clone();

        event.apply(&mut candidate)?;

        let sequence = self.journal.append(event)?;

        self.registry = candidate;

        Ok(sequence)
    }
}

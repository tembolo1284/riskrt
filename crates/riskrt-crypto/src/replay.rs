//! Journaled risk approval registry and deterministic replay.
//!
//! Mutation order:
//! validate candidate -> append -> sync -> publish.
//!
//! Read-only inspection uses the same replay validation
//! without opening the journal for append.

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

fn replay_registry(journal: &mut Journal) -> Result<ApprovalRegistry, ReplayError> {
    let first = journal.read_next()?.ok_or(ReplayError::MissingGenesis)?;

    let mut registry = first.event.open_registry()?;

    while let Some(record) = journal.read_next()? {
        record.event.apply(&mut registry)?;
    }

    Ok(registry)
}

/// Read-only reconstruction of a risk journal.
///
/// This is an inspection result, not a mutable execution
/// authority.
#[derive(Debug)]
pub struct JournalInspection {
    registry: ApprovalRegistry,

    last_sequence: u64,
}

impl JournalInspection {
    pub fn registry(&self) -> &ApprovalRegistry {
        &self.registry
    }

    pub const fn last_sequence(&self) -> u64 {
        self.last_sequence
    }
}

/// Inspect a stopped or otherwise quiescent journal.
///
/// Concurrent inspection of an actively changing journal
/// is not guaranteed to produce a consistent result.
pub fn inspect_journal(path: impl AsRef<Path>) -> Result<JournalInspection, ReplayError> {
    let mut journal = Journal::open_read_only(path.as_ref())?;

    let registry = replay_registry(&mut journal)?;

    Ok(JournalInspection {
        registry,

        last_sequence: journal.last_sequence(),
    })
}

/// Durable single-owner approval registry.
#[derive(Debug)]
pub struct JournaledRegistry {
    registry: ApprovalRegistry,

    journal: Journal,
}

impl JournaledRegistry {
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

        let registry = genesis.open_registry()?;

        let mut journal = Journal::create(path.as_ref())?;

        journal.append(genesis)?;

        Ok(Self { registry, journal })
    }

    /// Recover a complete registry from its durable journal.
    pub fn recover(path: impl AsRef<Path>) -> Result<Self, ReplayError> {
        let mut journal = Journal::open(path.as_ref())?;

        let registry = replay_registry(&mut journal)?;

        Ok(Self { registry, journal })
    }

    /// Diagnostic access to published state.
    ///
    /// After an I/O failure, the journal must be recovered
    /// before this state may support further decisions.
    pub fn registry(&self) -> &ApprovalRegistry {
        &self.registry
    }

    pub fn last_sequence(&self) -> u64 {
        self.journal.last_sequence()
    }

    pub fn is_poisoned(&self) -> bool {
        self.journal.is_poisoned()
    }

    /// Validate, append, synchronize and publish one event.
    pub fn commit(&mut self, event: RiskEvent) -> Result<u64, ReplayError> {
        if self.is_poisoned() {
            return Err(JournalError::Poisoned.into());
        }

        let mut candidate = self.registry.clone();

        event.apply(&mut candidate)?;

        let sequence = self.journal.append(event)?;

        self.registry = candidate;

        Ok(sequence)
    }
}

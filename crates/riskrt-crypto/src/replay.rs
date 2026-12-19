//! Journaled risk approval registry and deterministic replay.
//!
//! Mutation order:
//! validate candidate -> append -> sync -> publish.
//!
//! Writers retain exclusive journal ownership.
//! Read-only inspection acquires a shared journal lock.
//!
//! Structured status objects are diagnostic snapshots,
//! not execution authorizations.

use std::fmt;
use std::path::Path;

use crate::approval::ApprovalRecord;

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

/// Owned diagnostic representation of the published
/// or independently recovered journal state.
///
/// This object does not authenticate portfolio balances,
/// establish current market data or authorize execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalStatus {
    pub portfolio_id: String,

    pub last_sequence: u64,

    pub historical_approvals: usize,

    pub registry_capacity: usize,

    pub latest_policy_version: Option<u64>,

    pub latest_snapshot_version: Option<u64>,

    pub active_approval: Option<ApprovalRecord>,

    /// A poisoned writer cannot publish additional
    /// approval transitions until recovery succeeds.
    pub poisoned: bool,
}

impl JournalStatus {
    fn capture(registry: &ApprovalRegistry, last_sequence: u64, poisoned: bool) -> Self {
        Self {
            portfolio_id: registry.portfolio_id().to_owned(),

            last_sequence,

            historical_approvals: registry.len(),

            registry_capacity: registry.capacity(),

            latest_policy_version: registry.last_policy_version(),

            latest_snapshot_version: registry.last_snapshot_version(),

            active_approval: registry.active().cloned(),

            poisoned,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.active_approval.is_some()
    }

    pub fn remaining_registry_capacity(&self) -> usize {
        self.registry_capacity
            .saturating_sub(self.historical_approvals)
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
/// The shared lock is held throughout replay and is
/// released before the completed inspection is returned.
///
/// The inspection is a historical snapshot of journal state,
/// not a mutable execution authority.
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

    pub fn status(&self) -> JournalStatus {
        JournalStatus::capture(&self.registry, self.last_sequence, false)
    }
}

/// Inspect a journal while holding shared file ownership.
///
/// An active writer prevents independent inspection.
///
/// Multiple cooperating read-only inspectors may coexist.
pub fn inspect_journal(path: impl AsRef<Path>) -> Result<JournalInspection, ReplayError> {
    let mut journal = Journal::open_read_only(path.as_ref())?;

    let registry = replay_registry(&mut journal)?;

    Ok(JournalInspection {
        registry,

        last_sequence: journal.last_sequence(),
    })
}

/// Durable single-owner approval registry.
///
/// Exclusive journal ownership is held throughout the
/// registry object's lifetime.
#[derive(Debug)]
pub struct JournaledRegistry {
    registry: ApprovalRegistry,

    journal: Journal,
}

impl JournaledRegistry {
    /// Create a new journal without overwriting existing
    /// durable evidence.
    ///
    /// Initialization should be performed while other
    /// portfolio coordinators are stopped.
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
    ///
    /// Recovery establishes exclusive ownership before
    /// inspecting the header or replaying records.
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

    /// Capture structured status without opening another
    /// file handle or attempting to acquire another lock.
    ///
    /// This is the appropriate status path while the
    /// current process owns the journal.
    pub fn status(&self) -> JournalStatus {
        JournalStatus::capture(&self.registry, self.last_sequence(), self.is_poisoned())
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

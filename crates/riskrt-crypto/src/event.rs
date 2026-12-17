//! Persistable crypto approval lifecycle events.
//!
//! Events contain the inputs needed to reproduce accepted
//! registry transitions deterministically.
//!
//! Replay never reads the system clock or queries an
//! execution venue.

use std::fmt;

use crate::approval::{ApprovalRequest, TerminalEvidence, TerminalOutcome};

use crate::registry::{ApprovalRegistry, RegistryError};

use crate::{Policy, Snapshot, SpotOrder};

/// Explicit capacity bound for persistent registries.
pub const MAX_PERSISTED_CAPACITY: u64 = 65_536;

/// Owned representation of terminal reconciliation evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedTerminalEvidence {
    pub client_order_id: String,

    pub fingerprint: String,

    pub outcome: TerminalOutcome,

    pub terminal_at: u64,
}

impl OwnedTerminalEvidence {
    pub fn as_borrowed(&self) -> TerminalEvidence<'_> {
        TerminalEvidence {
            client_order_id: &self.client_order_id,

            fingerprint: &self.fingerprint,

            outcome: self.outcome,

            terminal_at: self.terminal_at,
        }
    }
}

/// A journaled lifecycle transition.
///
/// Only successfully validated transitions should be appended
/// to the durable journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RiskEvent {
    /// Genesis event establishing portfolio scope and capacity.
    Opened {
        portfolio_id: String,
        capacity: u64,
    },

    Reserved {
        policy: Policy,
        snapshot: Snapshot,
        request: ApprovalRequest,
        order: SpotOrder,
        now: u64,
    },

    Consumed {
        approval_id: String,
        fingerprint: String,
        policy: Policy,
        snapshot: Snapshot,
        now: u64,
    },

    Cancelled {
        approval_id: String,
        now: u64,
    },

    Expired {
        approval_id: String,
        now: u64,
    },

    Reconciled {
        approval_id: String,
        evidence: OwnedTerminalEvidence,
        snapshot: Snapshot,
        now: u64,
    },
}

/// Sequence numbers start at one and must be contiguous.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskRecord {
    pub sequence: u64,

    pub event: RiskEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventError {
    MissingGenesis,

    UnexpectedGenesis,

    InvalidCapacity,

    Registry(RegistryError),
}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Registry(error) => {
                write!(f, "registry transition rejected: {error}")
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for EventError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Registry(error) => Some(error),

            _ => None,
        }
    }
}

impl From<RegistryError> for EventError {
    fn from(value: RegistryError) -> Self {
        Self::Registry(value)
    }
}

impl RiskEvent {
    /// Reconstruct the initial empty registry from its
    /// persisted genesis event.
    pub fn open_registry(&self) -> Result<ApprovalRegistry, EventError> {
        let Self::Opened {
            portfolio_id,
            capacity,
        } = self
        else {
            return Err(EventError::MissingGenesis);
        };

        if *capacity == 0 || *capacity > MAX_PERSISTED_CAPACITY {
            return Err(EventError::InvalidCapacity);
        }

        let capacity = usize::try_from(*capacity).map_err(|_| EventError::InvalidCapacity)?;

        Ok(ApprovalRegistry::new(portfolio_id.clone(), capacity)?)
    }

    /// Apply an event using the registry's existing validation
    /// and transition methods.
    ///
    /// Replay does not bypass risk checks, duplicate protection,
    /// version consistency or reconciliation requirements.
    pub fn apply(&self, registry: &mut ApprovalRegistry) -> Result<(), EventError> {
        match self {
            Self::Opened { .. } => {
                return Err(EventError::UnexpectedGenesis);
            }

            Self::Reserved {
                policy,
                snapshot,
                request,
                order,
                now,
            } => {
                registry.reserve(policy, snapshot, request.clone(), order.clone(), *now)?;
            }

            Self::Consumed {
                approval_id,
                fingerprint,
                policy,
                snapshot,
                now,
            } => {
                registry.consume(approval_id, fingerprint, policy, snapshot, *now)?;
            }

            Self::Cancelled { approval_id, now } => {
                registry.cancel_unconsumed(approval_id, *now)?;
            }

            Self::Expired { approval_id, now } => {
                registry.expire_unconsumed(approval_id, *now)?;
            }

            Self::Reconciled {
                approval_id,
                evidence,
                snapshot,
                now,
            } => {
                registry.reconcile(approval_id, evidence.as_borrowed(), snapshot, *now)?;
            }
        }

        Ok(())
    }
}

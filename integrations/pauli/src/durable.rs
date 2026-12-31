//! Durable offline riskrt-to-Pauli integration.
//!
//! An approval reservation is journaled before it is returned.
//! A prepared order is returned only after durable consumption.
//!
//! This module does not perform live order submission.

pub mod eth_fixture;
pub mod ioc_fixture;
pub mod sell_fixture;

use std::error::Error;
use std::fmt;
use std::path::Path;

use pauli_core::ClientOrderId;

use pauli_intent::IntentError;
use pauli_intent::approval::RiskApproval;
use pauli_intent::intent::OrderIntent;

use pauli_intent::preparation::{ExecutionLimits, PreparedOrder, prepare_order};

use riskrt_crypto::{Policy, Snapshot};

use riskrt_crypto::approval::{ApprovalRecord, ApprovalRequest, ApprovalState};

use riskrt_crypto::event::{OwnedTerminalEvidence, RiskEvent};

use riskrt_crypto::journal::JournalError;

use riskrt_crypto::registry::{ApprovalRegistry, RegistryError};

use riskrt_crypto::replay::{JournaledRegistry, ReplayError};

use crate::{ReviewContext, ReviewError, normalize_intent, validate_review_context};

#[derive(Debug)]
pub enum DurableError {
    Review(ReviewError),

    Registry(RegistryError),

    Persistence(ReplayError),

    Pauli(IntentError),

    WrongJournalPortfolio,

    IntentMismatch,

    MissingCommittedRecord,
}

impl fmt::Display for DurableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Review(error) => {
                write!(f, "review error: {error}")
            }

            Self::Registry(error) => {
                write!(f, "registry error: {error}")
            }

            Self::Persistence(error) => {
                write!(f, "persistence error: {error}")
            }

            Self::Pauli(error) => {
                write!(f, "Pauli error: {error}")
            }

            Self::WrongJournalPortfolio => f.write_str("journal belongs to a different portfolio"),

            Self::IntentMismatch => f.write_str("intent differs from the reserved order"),

            Self::MissingCommittedRecord => f.write_str("committed reservation record is missing"),
        }
    }
}

impl Error for DurableError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Review(error) => Some(error),

            Self::Registry(error) => Some(error),

            Self::Persistence(error) => Some(error),

            Self::Pauli(error) => Some(error),

            _ => None,
        }
    }
}

impl From<ReviewError> for DurableError {
    fn from(value: ReviewError) -> Self {
        Self::Review(value)
    }
}

impl From<RegistryError> for DurableError {
    fn from(value: RegistryError) -> Self {
        Self::Registry(value)
    }
}

impl From<ReplayError> for DurableError {
    fn from(value: ReplayError) -> Self {
        Self::Persistence(value)
    }
}

impl From<IntentError> for DurableError {
    fn from(value: IntentError) -> Self {
        Self::Pauli(value)
    }
}

/// Evidence of a successfully journaled reservation.
///
/// This receipt does not authorize submission.
#[derive(Debug, Clone)]
pub struct DurableReservation {
    pub sequence: u64,

    pub record: ApprovalRecord,
}

/// Evidence of durable consumption and successful local
/// Pauli preparation.
///
/// The prepared order remains an offline object.
#[derive(Debug)]
pub struct DurablePrepared {
    pub sequence: u64,

    pub prepared: PreparedOrder,
}

/// Single-owner durable risk coordinator for one portfolio.
#[derive(Debug)]
pub struct DurableReviewer {
    durable: JournaledRegistry,
}

impl DurableReviewer {
    pub fn create(
        path: impl AsRef<Path>,
        portfolio_id: impl Into<String>,
        capacity: usize,
    ) -> Result<Self, DurableError> {
        Ok(Self {
            durable: JournaledRegistry::create(path, portfolio_id, capacity)?,
        })
    }

    /// Recover an existing journal.
    ///
    /// The expected portfolio is independently supplied by
    /// the caller and checked against the persisted genesis.
    pub fn recover(path: impl AsRef<Path>, expected_portfolio: &str) -> Result<Self, DurableError> {
        let durable = JournaledRegistry::recover(path)?;

        if durable.registry().portfolio_id() != expected_portfolio {
            return Err(DurableError::WrongJournalPortfolio);
        }

        Ok(Self { durable })
    }

    pub fn registry(&self) -> &ApprovalRegistry {
        self.durable.registry()
    }

    pub fn last_sequence(&self) -> u64 {
        self.durable.last_sequence()
    }

    pub fn is_poisoned(&self) -> bool {
        self.durable.is_poisoned()
    }

    fn ensure_healthy(&self) -> Result<(), DurableError> {
        if self.is_poisoned() {
            return Err(ReplayError::Journal(JournalError::Poisoned).into());
        }

        Ok(())
    }

    /// Assess the exact Pauli order and durably reserve
    /// portfolio resources.
    pub fn reserve(
        &mut self,
        policy: &Policy,
        snapshot: &Snapshot,
        context: ReviewContext<'_>,
        intent: &OrderIntent,
        approval_id: ClientOrderId,
        now: u64,
    ) -> Result<DurableReservation, DurableError> {
        self.ensure_healthy()?;

        let requested_expires_at = validate_review_context(context, intent, now)?;

        let order = normalize_intent(intent)?;

        let request = ApprovalRequest {
            approval_id: approval_id.as_str().to_owned(),

            client_order_id: intent.order().client_order_id().as_str().to_owned(),

            proposal_id: intent.identity().proposal_id().as_str().to_owned(),

            leg_id: intent.identity().leg_id().as_str().to_owned(),

            fingerprint: intent.fingerprint().to_string(),

            requested_expires_at,
        };

        let sequence = self.durable.commit(RiskEvent::Reserved {
            policy: policy.clone(),

            snapshot: snapshot.clone(),

            request,

            order,

            now,
        })?;

        let record = self
            .durable
            .registry()
            .get(approval_id.as_str())
            .cloned()
            .ok_or(DurableError::MissingCommittedRecord)?;

        Ok(DurableReservation { sequence, record })
    }

    /// Prepare the exact order locally and durably consume
    /// the reservation before returning the prepared order.
    pub fn prepare_and_consume(
        &mut self,
        approval_id: &ClientOrderId,
        intent: &OrderIntent,
        policy: &Policy,
        snapshot: &Snapshot,
        limits: &ExecutionLimits,
        now: u64,
    ) -> Result<DurablePrepared, DurableError> {
        self.ensure_healthy()?;

        let record = self
            .durable
            .registry()
            .get(approval_id.as_str())
            .ok_or(RegistryError::UnknownApproval)?;

        if record.state() != ApprovalState::Reserved {
            return Err(RegistryError::InvalidTransition.into());
        }

        let fingerprint = intent.fingerprint().to_string();

        if record.fingerprint() != fingerprint.as_str() {
            return Err(RegistryError::FingerprintMismatch.into());
        }

        if record.is_expired(now) {
            return Err(RegistryError::ApprovalExpired.into());
        }

        let normalized = normalize_intent(intent)?;

        if record.order() != &normalized {
            return Err(DurableError::IntentMismatch);
        }

        let approval = RiskApproval::from_trusted_service(
            approval_id.clone(),
            intent.fingerprint(),
            record.issued_at(),
            record.expires_at(),
        )?;

        approval.validate(intent, now)?;

        // Local execution preparation has no venue side effects.
        // It must succeed before durable consumption.

        let prepared = prepare_order(intent, &approval, limits, now)?;

        // No prepared order is released unless this durable
        // transition succeeds.

        let sequence = self.durable.commit(RiskEvent::Consumed {
            approval_id: approval_id.as_str().to_owned(),

            fingerprint,

            policy: policy.clone(),

            snapshot: snapshot.clone(),

            now,
        })?;

        Ok(DurablePrepared { sequence, prepared })
    }

    pub fn cancel_unconsumed(
        &mut self,
        approval_id: &ClientOrderId,
        now: u64,
    ) -> Result<u64, DurableError> {
        self.ensure_healthy()?;

        Ok(self.durable.commit(RiskEvent::Cancelled {
            approval_id: approval_id.as_str().to_owned(),

            now,
        })?)
    }

    pub fn expire_unconsumed(
        &mut self,
        approval_id: &ClientOrderId,
        now: u64,
    ) -> Result<u64, DurableError> {
        self.ensure_healthy()?;

        Ok(self.durable.commit(RiskEvent::Expired {
            approval_id: approval_id.as_str().to_owned(),

            now,
        })?)
    }

    /// Release a consumed reservation after trusted terminal
    /// evidence and a newer reconciled snapshot.
    pub fn reconcile(
        &mut self,
        approval_id: &ClientOrderId,
        evidence: OwnedTerminalEvidence,
        snapshot: &Snapshot,
        now: u64,
    ) -> Result<u64, DurableError> {
        self.ensure_healthy()?;

        Ok(self.durable.commit(RiskEvent::Reconciled {
            approval_id: approval_id.as_str().to_owned(),

            evidence,

            snapshot: snapshot.clone(),

            now,
        })?)
    }
}

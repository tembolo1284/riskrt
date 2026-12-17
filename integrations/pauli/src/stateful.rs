//! Stateful offline riskrt-to-Pauli integration.
//!
//! The coordinator owns a single portfolio approval registry.
//!
//! An intent must first reserve risk capacity. A prepared
//! Pauli order is returned only after successful single-use
//! approval consumption.
//!
//! Nothing in this module submits orders or communicates
//! with an execution venue.

use std::error::Error;
use std::fmt;

use pauli_core::ClientOrderId;

use pauli_intent::IntentError;
use pauli_intent::approval::RiskApproval;
use pauli_intent::intent::OrderIntent;

use pauli_intent::preparation::{ExecutionLimits, PreparedOrder, prepare_order};

use riskrt_crypto::{Policy, Snapshot};

use riskrt_crypto::approval::{ApprovalRecord, ApprovalRequest, ApprovalState, TerminalEvidence};

use riskrt_crypto::registry::{ApprovalRegistry, RegistryError};

use crate::{ReviewContext, ReviewError, normalize_intent, validate_review_context};

#[derive(Debug)]
pub enum StatefulError {
    Review(ReviewError),

    Registry(RegistryError),

    Pauli(IntentError),

    IntentMismatch,
}

impl fmt::Display for StatefulError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Review(error) => {
                write!(f, "review error: {error}")
            }

            Self::Registry(error) => {
                write!(f, "approval registry error: {error}")
            }

            Self::Pauli(error) => {
                write!(f, "Pauli preparation error: {error}")
            }

            Self::IntentMismatch => {
                f.write_str("normalized intent does not match the reserved order")
            }
        }
    }
}

impl Error for StatefulError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Review(error) => Some(error),

            Self::Registry(error) => Some(error),

            Self::Pauli(error) => Some(error),

            Self::IntentMismatch => None,
        }
    }
}

impl From<ReviewError> for StatefulError {
    fn from(value: ReviewError) -> Self {
        Self::Review(value)
    }
}

impl From<RegistryError> for StatefulError {
    fn from(value: RegistryError) -> Self {
        Self::Registry(value)
    }
}

impl From<IntentError> for StatefulError {
    fn from(value: IntentError) -> Self {
        Self::Pauli(value)
    }
}

/// Stateful offline coordinator.
///
/// Registry mutation is controlled through this adapter.
/// External callers receive read-only registry access.
#[derive(Debug)]
pub struct StatefulReviewer {
    registry: ApprovalRegistry,
}

impl StatefulReviewer {
    pub fn new(portfolio_id: impl Into<String>, capacity: usize) -> Result<Self, StatefulError> {
        Ok(Self {
            registry: ApprovalRegistry::new(portfolio_id, capacity)?,
        })
    }

    pub fn registry(&self) -> &ApprovalRegistry {
        &self.registry
    }

    /// Independently assess and reserve risk capacity for the
    /// exact immutable Pauli intent.
    ///
    /// A reservation does not yet expose a Pauli RiskApproval.
    pub fn reserve(
        &mut self,
        policy: &Policy,
        snapshot: &Snapshot,
        context: ReviewContext<'_>,
        intent: &OrderIntent,
        approval_id: ClientOrderId,
        now: u64,
    ) -> Result<ApprovalRecord, StatefulError> {
        let requested_expires_at = validate_review_context(context, intent, now)?;

        let normalized = normalize_intent(intent)?;

        let request = ApprovalRequest {
            approval_id: approval_id.as_str().to_owned(),

            client_order_id: intent.order().client_order_id().as_str().to_owned(),

            proposal_id: intent.identity().proposal_id().as_str().to_owned(),

            leg_id: intent.identity().leg_id().as_str().to_owned(),

            fingerprint: intent.fingerprint().to_string(),

            requested_expires_at,
        };

        let record = self
            .registry
            .reserve(policy, snapshot, request, normalized, now)?;

        Ok(record)
    }

    /// Perform local Pauli execution preparation and consume
    /// the existing risk approval exactly once.
    ///
    /// Order:
    ///
    /// 1. Resolve the reserved record.
    /// 2. Verify the original intent fingerprint.
    /// 3. Verify the normalized economic fields.
    /// 4. Construct an internal offline Pauli RiskApproval.
    /// 5. Apply Pauli's independent execution limits.
    /// 6. Consume the registry approval.
    /// 7. Return the prepared offline order.
    ///
    /// Preparation is local and has no venue side effects.
    /// If preparation fails, the reservation remains unconsumed.
    ///
    /// The prepared order is not live execution authority.
    pub fn prepare_and_consume(
        &mut self,
        approval_id: &ClientOrderId,
        intent: &OrderIntent,
        policy: &Policy,
        snapshot: &Snapshot,
        limits: &ExecutionLimits,
        now: u64,
    ) -> Result<PreparedOrder, StatefulError> {
        let record = self
            .registry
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
            return Err(StatefulError::IntentMismatch);
        }

        // This temporary approval is not exposed to the caller.

        let approval = RiskApproval::from_trusted_service(
            approval_id.clone(),
            intent.fingerprint(),
            record.issued_at(),
            record.expires_at(),
        )?;

        approval.validate(intent, now)?;

        // Pauli independently validates execution limits.
        // No execution venue is contacted.

        let prepared = prepare_order(intent, &approval, limits, now)?;

        // Consumption is the final state-changing operation.
        // If it fails, the local prepared order is discarded.

        self.registry
            .consume(approval_id.as_str(), &fingerprint, policy, snapshot, now)?;

        Ok(prepared)
    }

    /// Cancel an approval before it has been consumed.
    pub fn cancel_unconsumed(
        &mut self,
        approval_id: &ClientOrderId,
        now: u64,
    ) -> Result<(), StatefulError> {
        self.registry.cancel_unconsumed(approval_id.as_str(), now)?;

        Ok(())
    }

    /// Expire an outstanding unconsumed reservation.
    pub fn expire_unconsumed(
        &mut self,
        approval_id: &ClientOrderId,
        now: u64,
    ) -> Result<(), StatefulError> {
        self.registry.expire_unconsumed(approval_id.as_str(), now)?;

        Ok(())
    }

    /// Release a consumed reservation only after trusted
    /// terminal reconciliation and a newer snapshot.
    ///
    /// The supplied evidence must be independently established
    /// by the execution reconciliation component.
    pub fn reconcile(
        &mut self,
        approval_id: &ClientOrderId,
        evidence: TerminalEvidence<'_>,
        snapshot: &Snapshot,
        now: u64,
    ) -> Result<(), StatefulError> {
        self.registry
            .reconcile(approval_id.as_str(), evidence, snapshot, now)?;

        Ok(())
    }
}

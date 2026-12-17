//! Bounded, single-owner crypto risk approval registry.
//!
//! One registry covers one portfolio.
//!
//! At most one approval may be active at a time.
//!
//! Consumed approvals retain their reservations until trusted
//! terminal reconciliation and a newer portfolio snapshot.
//!
//! Records are retained as duplicate-protection tombstones.
//! This implementation is in-memory and does not provide
//! restart recovery or authenticated execution authority.

use std::collections::BTreeMap;
use std::fmt;

use crate::approval::{
    ApprovalRecord, ApprovalRequest, ApprovalState, MAX_APPROVAL_LIFETIME_SECONDS, TerminalEvidence,
};

use crate::reservation::Reservation;

use crate::{Policy, Reject, Snapshot, SpotOrder, assess_spot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryError {
    InvalidCapacity,

    InvalidPortfolio,

    InvalidIdentity,

    InvalidLifetime,

    ClockRegression,

    WrongPortfolio,

    PortfolioBusy,

    RegistryFull,

    DuplicateApprovalId,

    DuplicateClientOrderId,

    DuplicateFingerprint,

    DuplicateProposalLeg,

    PolicyVersionRegressed,

    PolicyVersionConflict,

    SnapshotVersionRegressed,

    SnapshotVersionConflict,

    SnapshotTimeRegressed,

    UnknownApproval,

    InvalidTransition,

    FingerprintMismatch,

    ApprovalExpired,

    ApprovalNotExpired,

    EvidenceChanged,

    InvalidTerminalEvidence,

    RiskRejected(Reject),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RiskRejected(reason) => {
                write!(f, "risk assessment rejected: {reason}")
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for RegistryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RiskRejected(reason) => Some(reason),
            _ => None,
        }
    }
}

impl From<Reject> for RegistryError {
    fn from(value: Reject) -> Self {
        Self::RiskRejected(value)
    }
}

/// Single-owner approval registry.
///
/// Mutating operations require exclusive access through &mut self.
///
/// The registry is intentionally not internally synchronized.
/// A future service should assign ownership to a dedicated
/// risk-control component.
#[derive(Debug, Clone)]
pub struct ApprovalRegistry {
    portfolio_id: String,

    capacity: usize,

    records: BTreeMap<String, ApprovalRecord>,

    active_id: Option<String>,

    last_policy: Option<Policy>,

    last_snapshot: Option<Snapshot>,

    last_now: Option<u64>,
}

impl ApprovalRegistry {
    pub fn new(portfolio_id: impl Into<String>, capacity: usize) -> Result<Self, RegistryError> {
        let portfolio_id = portfolio_id.into();

        if portfolio_id.trim().is_empty() || portfolio_id.len() > 128 {
            return Err(RegistryError::InvalidPortfolio);
        }

        if capacity == 0 {
            return Err(RegistryError::InvalidCapacity);
        }

        Ok(Self {
            portfolio_id,

            capacity,

            records: BTreeMap::new(),

            active_id: None,

            last_policy: None,

            last_snapshot: None,

            last_now: None,
        })
    }

    pub fn portfolio_id(&self) -> &str {
        &self.portfolio_id
    }

    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn is_busy(&self) -> bool {
        self.active_id.is_some()
    }

    pub fn get(&self, approval_id: &str) -> Option<&ApprovalRecord> {
        self.records.get(approval_id)
    }

    pub fn active(&self) -> Option<&ApprovalRecord> {
        self.active_id
            .as_deref()
            .and_then(|id| self.records.get(id))
    }

    pub fn active_reservation(&self) -> Option<&Reservation> {
        self.active().map(ApprovalRecord::reservation)
    }

    pub fn last_snapshot_version(&self) -> Option<u64> {
        self.last_snapshot.as_ref().map(|snapshot| snapshot.version)
    }

    pub fn last_policy_version(&self) -> Option<u64> {
        self.last_policy.as_ref().map(|policy| policy.version)
    }

    fn check_clock(&self, now: u64) -> Result<(), RegistryError> {
        if self.last_now.is_some_and(|previous| now < previous) {
            return Err(RegistryError::ClockRegression);
        }

        Ok(())
    }

    fn check_policy_version(&self, policy: &Policy) -> Result<(), RegistryError> {
        if let Some(previous) = &self.last_policy {
            if policy.version < previous.version {
                return Err(RegistryError::PolicyVersionRegressed);
            }

            if policy.version == previous.version && policy != previous {
                return Err(RegistryError::PolicyVersionConflict);
            }
        }

        Ok(())
    }

    fn check_snapshot_version(&self, snapshot: &Snapshot) -> Result<(), RegistryError> {
        if let Some(previous) = &self.last_snapshot {
            if snapshot.version < previous.version {
                return Err(RegistryError::SnapshotVersionRegressed);
            }

            if snapshot.version == previous.version && snapshot != previous {
                return Err(RegistryError::SnapshotVersionConflict);
            }

            if snapshot.observed_at < previous.observed_at {
                return Err(RegistryError::SnapshotTimeRegressed);
            }
        }

        Ok(())
    }

    fn check_duplicate(&self, request: &ApprovalRequest) -> Result<(), RegistryError> {
        if self.records.contains_key(&request.approval_id) {
            return Err(RegistryError::DuplicateApprovalId);
        }

        for record in self.records.values() {
            let previous = record.request();

            if request.client_order_id == previous.client_order_id {
                return Err(RegistryError::DuplicateClientOrderId);
            }

            if request.fingerprint == previous.fingerprint {
                return Err(RegistryError::DuplicateFingerprint);
            }

            if request.proposal_id == previous.proposal_id && request.leg_id == previous.leg_id {
                return Err(RegistryError::DuplicateProposalLeg);
            }
        }

        Ok(())
    }

    fn active_record(&self, approval_id: &str) -> Result<&ApprovalRecord, RegistryError> {
        let record = self
            .records
            .get(approval_id)
            .ok_or(RegistryError::UnknownApproval)?;

        if self.active_id.as_deref() != Some(approval_id) {
            return Err(RegistryError::InvalidTransition);
        }

        Ok(record)
    }

    /// Assess and reserve risk resources as one local operation.
    ///
    /// The registry performs the risk assessment itself.
    /// It does not accept arbitrary caller-supplied Assessment values.
    pub fn reserve(
        &mut self,
        policy: &Policy,
        snapshot: &Snapshot,
        request: ApprovalRequest,
        order: SpotOrder,
        now: u64,
    ) -> Result<ApprovalRecord, RegistryError> {
        self.check_clock(now)?;

        if policy.portfolio_id != self.portfolio_id
            || snapshot.portfolio_id != self.portfolio_id
            || order.portfolio_id != self.portfolio_id
        {
            return Err(RegistryError::WrongPortfolio);
        }

        if self.is_busy() {
            return Err(RegistryError::PortfolioBusy);
        }

        if !request.valid_identity() {
            return Err(RegistryError::InvalidIdentity);
        }

        let requested_lifetime = request
            .requested_expires_at
            .checked_sub(now)
            .ok_or(RegistryError::InvalidLifetime)?;

        if requested_lifetime == 0 || requested_lifetime > MAX_APPROVAL_LIFETIME_SECONDS {
            return Err(RegistryError::InvalidLifetime);
        }

        self.check_duplicate(&request)?;

        if self.records.len() >= self.capacity {
            return Err(RegistryError::RegistryFull);
        }

        self.check_policy_version(policy)?;

        self.check_snapshot_version(snapshot)?;

        let assessment = assess_spot(policy, snapshot, &order, now)?;

        let expires_at = request.requested_expires_at.min(assessment.valid_until);

        if expires_at <= now {
            return Err(RegistryError::InvalidLifetime);
        }

        let approval_id = request.approval_id.clone();

        let record = ApprovalRecord::new(request, order, assessment, now, expires_at);

        // No state is changed before all validation has passed.

        self.records.insert(approval_id.clone(), record.clone());

        self.active_id = Some(approval_id);

        self.last_policy = Some(policy.clone());

        self.last_snapshot = Some(snapshot.clone());

        self.last_now = Some(now);

        Ok(record)
    }

    /// Consume an approval exactly once.
    ///
    /// The caller must supply the currently established policy
    /// and snapshot. They must agree exactly with the evidence
    /// used during reservation.
    ///
    /// A successful consumption does not imply that submission
    /// to an execution venue has occurred.
    pub fn consume(
        &mut self,
        approval_id: &str,
        fingerprint: &str,
        policy: &Policy,
        snapshot: &Snapshot,
        now: u64,
    ) -> Result<(), RegistryError> {
        self.check_clock(now)?;

        let record = self.active_record(approval_id)?;

        if record.state() != ApprovalState::Reserved {
            return Err(RegistryError::InvalidTransition);
        }

        if record.fingerprint() != fingerprint {
            return Err(RegistryError::FingerprintMismatch);
        }

        if record.is_expired(now) {
            return Err(RegistryError::ApprovalExpired);
        }

        if self.last_policy.as_ref() != Some(policy)
            || self.last_snapshot.as_ref() != Some(snapshot)
        {
            return Err(RegistryError::EvidenceChanged);
        }

        // Revalidate the original order immediately before
        // changing the approval's lifecycle state.

        assess_spot(policy, snapshot, record.order(), now)?;

        let record = self
            .records
            .get_mut(approval_id)
            .ok_or(RegistryError::UnknownApproval)?;

        record.set_state(ApprovalState::Consumed { at: now });

        self.last_now = Some(now);

        // The active reservation is deliberately retained.

        Ok(())
    }

    /// Cancel an approval that has never been consumed.
    ///
    /// This must not be used to cancel a submitted or uncertain
    /// execution order.
    pub fn cancel_unconsumed(&mut self, approval_id: &str, now: u64) -> Result<(), RegistryError> {
        self.check_clock(now)?;

        let record = self.active_record(approval_id)?;

        if record.state() != ApprovalState::Reserved {
            return Err(RegistryError::InvalidTransition);
        }

        self.close_active(
            approval_id,
            ApprovalState::CancelledBeforeConsume { at: now },
            now,
        )
    }

    /// Release an expired approval only if it was never consumed.
    pub fn expire_unconsumed(&mut self, approval_id: &str, now: u64) -> Result<(), RegistryError> {
        self.check_clock(now)?;

        let record = self.active_record(approval_id)?;

        if record.state() != ApprovalState::Reserved {
            return Err(RegistryError::InvalidTransition);
        }

        if !record.is_expired(now) {
            return Err(RegistryError::ApprovalNotExpired);
        }

        self.close_active(
            approval_id,
            ApprovalState::ExpiredBeforeConsume { at: now },
            now,
        )
    }

    /// Reconcile a consumed approval using trusted terminal evidence.
    ///
    /// The replacement account snapshot must:
    ///
    /// - Belong to the same portfolio.
    /// - Be complete and idle.
    /// - Have a strictly newer version.
    /// - Be observed strictly after the terminal outcome.
    /// - Be sufficiently recent.
    ///
    /// This method trusts the external reconciler's assertion
    /// that the terminal outcome and resulting balances
    /// have been independently verified.
    pub fn reconcile(
        &mut self,
        approval_id: &str,
        evidence: TerminalEvidence<'_>,
        snapshot: &Snapshot,
        now: u64,
    ) -> Result<(), RegistryError> {
        self.check_clock(now)?;

        let record = self.active_record(approval_id)?;

        let consumed_at = match record.state() {
            ApprovalState::Consumed { at } => at,

            _ => {
                return Err(RegistryError::InvalidTransition);
            }
        };

        if record.client_order_id() != evidence.client_order_id
            || record.fingerprint() != evidence.fingerprint
        {
            return Err(RegistryError::InvalidTerminalEvidence);
        }

        if snapshot.portfolio_id != self.portfolio_id {
            return Err(RegistryError::WrongPortfolio);
        }

        let previous_snapshot_version = record.assessment().snapshot_version;

        if !snapshot.complete_and_idle
            || snapshot.version <= previous_snapshot_version
            || evidence.terminal_at < consumed_at
            || evidence.terminal_at > now
            || snapshot.observed_at <= evidence.terminal_at
            || snapshot.observed_at > now
        {
            return Err(RegistryError::InvalidTerminalEvidence);
        }

        let policy = self
            .last_policy
            .as_ref()
            .ok_or(RegistryError::InvalidTerminalEvidence)?;

        if now - snapshot.observed_at > policy.max_age_seconds {
            return Err(RegistryError::InvalidTerminalEvidence);
        }

        self.check_snapshot_version(snapshot)?;

        self.close_active(
            approval_id,
            ApprovalState::Reconciled {
                at: now,
                snapshot_version: snapshot.version,
                outcome: evidence.outcome,
            },
            now,
        )?;

        // Preserve the new snapshot as a version watermark.
        // Future orders cannot revert to the pre-fill snapshot.

        self.last_snapshot = Some(snapshot.clone());

        Ok(())
    }

    fn close_active(
        &mut self,
        approval_id: &str,
        state: ApprovalState,
        now: u64,
    ) -> Result<(), RegistryError> {
        if self.active_id.as_deref() != Some(approval_id) || !state.is_terminal() {
            return Err(RegistryError::InvalidTransition);
        }

        let record = self
            .records
            .get_mut(approval_id)
            .ok_or(RegistryError::UnknownApproval)?;

        record.set_state(state);

        self.active_id = None;

        self.last_now = Some(now);

        // The record is retained to prevent duplicate reuse.

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::approval::TerminalOutcome;

    use crate::{Asset, AssetState, ProductLimits, Side, Units};

    const NOW: u64 = 1_000;

    const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

    const UNITS: Units = Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    };

    fn fixture() -> (Policy, Snapshot, SpotOrder) {
        let policy = Policy {
            enabled: true,

            version: 1,

            portfolio_id: PORTFOLIO.to_owned(),

            max_age_seconds: 10,

            max_price_deviation_bps: 100,

            fee_buffer_bps: 100,

            max_gross_position_cents: 1_000,

            products: BTreeMap::from([(
                Asset::Btc,
                ProductLimits {
                    units: UNITS,
                    max_order_lots: 10_000,
                    max_order_cents: 900,
                    max_position_cents: 1_000,
                },
            )]),
        };

        let snapshot = Snapshot {
            version: 1,

            portfolio_id: PORTFOLIO.to_owned(),

            observed_at: NOW,

            complete_and_idle: true,

            available_usd_cents: 1_000,

            assets: BTreeMap::from([(
                Asset::Btc,
                AssetState {
                    units: UNITS,
                    position_lots: 0,
                    available_lots: 0,
                    mark_ticks: 9_000_000,
                    mark_observed_at: NOW,
                },
            )]),
        };

        let order = SpotOrder {
            portfolio_id: PORTFOLIO.to_owned(),

            asset: Asset::Btc,

            side: Side::Buy,

            units: UNITS,

            lots: 10_000,

            limit_ticks: 9_000_000,
        };

        (policy, snapshot, order)
    }

    fn request(number: u64) -> ApprovalRequest {
        ApprovalRequest {
            approval_id: format!("approval-{number}"),

            client_order_id: format!("order-{number}"),

            proposal_id: format!("proposal-{number}"),

            leg_id: "spot-leg".to_owned(),

            fingerprint: format!("{number:064x}"),

            requested_expires_at: NOW + 30,
        }
    }

    fn registry() -> ApprovalRegistry {
        ApprovalRegistry::new(PORTFOLIO, 16).unwrap()
    }

    fn terminal_evidence(record: &ApprovalRecord) -> TerminalEvidence<'_> {
        TerminalEvidence {
            client_order_id: record.client_order_id(),

            fingerprint: record.fingerprint(),

            outcome: TerminalOutcome::Cancelled,

            terminal_at: NOW + 2,
        }
    }

    #[test]
    fn reservation_commits_cash_and_risk_capacity() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        let record = registry
            .reserve(&policy, &snapshot, request(1), order, NOW)
            .unwrap();

        assert_eq!(record.state(), ApprovalState::Reserved);

        assert_eq!(record.expires_at(), NOW + 11);

        assert!(registry.is_busy());

        assert_eq!(
            registry.active_reservation().unwrap().reserved_usd_cents(),
            909
        );

        assert_eq!(registry.last_snapshot_version(), Some(1));
    }

    #[test]
    fn prevents_concurrent_portfolio_reservations() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        registry
            .reserve(&policy, &snapshot, request(1), order.clone(), NOW)
            .unwrap();

        let result = registry.reserve(&policy, &snapshot, request(2), order, NOW);

        assert_eq!(result, Err(RegistryError::PortfolioBusy));

        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn rejected_risk_does_not_create_reservation() {
        let (policy, mut snapshot, order) = fixture();

        snapshot.available_usd_cents = 908;

        let mut registry = registry();

        let result = registry.reserve(&policy, &snapshot, request(1), order, NOW);

        assert_eq!(
            result,
            Err(RegistryError::RiskRejected(Reject::InsufficientUsd))
        );

        assert!(registry.is_empty());

        assert!(!registry.is_busy());
    }

    #[test]
    fn cancellation_retains_duplicate_tombstones() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        registry
            .reserve(&policy, &snapshot, request(1), order.clone(), NOW)
            .unwrap();

        registry.cancel_unconsumed("approval-1", NOW + 1).unwrap();

        assert!(!registry.is_busy());

        assert_eq!(registry.len(), 1);

        let result = registry.reserve(&policy, &snapshot, request(1), order.clone(), NOW + 1);

        assert_eq!(result, Err(RegistryError::DuplicateApprovalId));

        registry
            .reserve(&policy, &snapshot, request(2), order, NOW + 1)
            .unwrap();

        assert!(registry.is_busy());
    }

    #[test]
    fn rejects_duplicate_execution_identity() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        let first = request(1);

        registry
            .reserve(&policy, &snapshot, first.clone(), order.clone(), NOW)
            .unwrap();

        registry.cancel_unconsumed("approval-1", NOW + 1).unwrap();

        let mut duplicate = request(2);

        duplicate.client_order_id = first.client_order_id.clone();

        assert_eq!(
            registry.reserve(&policy, &snapshot, duplicate, order.clone(), NOW + 1,),
            Err(RegistryError::DuplicateClientOrderId)
        );

        let mut duplicate = request(3);

        duplicate.fingerprint = first.fingerprint.clone();

        assert_eq!(
            registry.reserve(&policy, &snapshot, duplicate, order.clone(), NOW + 1,),
            Err(RegistryError::DuplicateFingerprint)
        );

        let mut duplicate = request(4);

        duplicate.proposal_id = first.proposal_id.clone();

        duplicate.leg_id = first.leg_id.clone();

        assert_eq!(
            registry.reserve(&policy, &snapshot, duplicate, order, NOW + 1,),
            Err(RegistryError::DuplicateProposalLeg)
        );
    }

    #[test]
    fn approval_can_only_be_consumed_once() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        let record = registry
            .reserve(&policy, &snapshot, request(1), order, NOW)
            .unwrap();

        registry
            .consume(
                record.approval_id(),
                record.fingerprint(),
                &policy,
                &snapshot,
                NOW + 1,
            )
            .unwrap();

        assert_eq!(
            registry.active().unwrap().state(),
            ApprovalState::Consumed { at: NOW + 1 }
        );

        assert_eq!(
            registry.consume(
                record.approval_id(),
                record.fingerprint(),
                &policy,
                &snapshot,
                NOW + 1,
            ),
            Err(RegistryError::InvalidTransition)
        );

        assert!(registry.is_busy());
    }

    #[test]
    fn consumption_requires_matching_fingerprint() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        registry
            .reserve(&policy, &snapshot, request(1), order, NOW)
            .unwrap();

        assert_eq!(
            registry.consume("approval-1", &"f".repeat(64), &policy, &snapshot, NOW + 1,),
            Err(RegistryError::FingerprintMismatch)
        );

        assert_eq!(registry.active().unwrap().state(), ApprovalState::Reserved);
    }

    #[test]
    fn changed_risk_evidence_prevents_consumption() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        let record = registry
            .reserve(&policy, &snapshot, request(1), order, NOW)
            .unwrap();

        let mut changed_policy = policy.clone();

        changed_policy.enabled = false;

        changed_policy.version += 1;

        assert_eq!(
            registry.consume(
                record.approval_id(),
                record.fingerprint(),
                &changed_policy,
                &snapshot,
                NOW + 1,
            ),
            Err(RegistryError::EvidenceChanged)
        );

        let mut changed_snapshot = snapshot.clone();

        changed_snapshot.version += 1;

        assert_eq!(
            registry.consume(
                record.approval_id(),
                record.fingerprint(),
                &policy,
                &changed_snapshot,
                NOW + 1,
            ),
            Err(RegistryError::EvidenceChanged)
        );
    }

    #[test]
    fn unconsumed_expiry_releases_reservation() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        let record = registry
            .reserve(&policy, &snapshot, request(1), order, NOW)
            .unwrap();

        let expires_at = record.expires_at();

        assert_eq!(
            registry.expire_unconsumed(record.approval_id(), expires_at - 1,),
            Err(RegistryError::ApprovalNotExpired)
        );

        assert_eq!(
            registry.consume(
                record.approval_id(),
                record.fingerprint(),
                &policy,
                &snapshot,
                expires_at,
            ),
            Err(RegistryError::ApprovalExpired)
        );

        registry
            .expire_unconsumed(record.approval_id(), expires_at)
            .unwrap();

        assert!(!registry.is_busy());

        assert!(registry.active_reservation().is_none());

        assert_eq!(
            registry.get(record.approval_id()).unwrap().state(),
            ApprovalState::ExpiredBeforeConsume { at: expires_at }
        );
    }

    #[test]
    fn consumed_approval_remains_reserved_after_expiry() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        let record = registry
            .reserve(&policy, &snapshot, request(1), order, NOW)
            .unwrap();

        registry
            .consume(
                record.approval_id(),
                record.fingerprint(),
                &policy,
                &snapshot,
                NOW + 1,
            )
            .unwrap();

        assert_eq!(
            registry.expire_unconsumed(record.approval_id(), record.expires_at() + 1,),
            Err(RegistryError::InvalidTransition)
        );

        assert_eq!(
            registry.cancel_unconsumed(record.approval_id(), record.expires_at() + 1,),
            Err(RegistryError::InvalidTransition)
        );

        assert!(registry.is_busy());

        assert!(registry.active_reservation().is_some());
    }

    #[test]
    fn reconciliation_requires_newer_complete_snapshot() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        let record = registry
            .reserve(&policy, &snapshot, request(1), order.clone(), NOW)
            .unwrap();

        registry
            .consume(
                record.approval_id(),
                record.fingerprint(),
                &policy,
                &snapshot,
                NOW + 1,
            )
            .unwrap();

        let evidence = terminal_evidence(&record);

        assert_eq!(
            registry.reconcile(record.approval_id(), evidence, &snapshot, NOW + 3,),
            Err(RegistryError::InvalidTerminalEvidence)
        );

        let mut refreshed = snapshot.clone();

        refreshed.version += 1;

        refreshed.observed_at = NOW + 3;

        refreshed.complete_and_idle = false;

        assert_eq!(
            registry.reconcile(record.approval_id(), evidence, &refreshed, NOW + 3,),
            Err(RegistryError::InvalidTerminalEvidence)
        );

        refreshed.complete_and_idle = true;

        registry
            .reconcile(record.approval_id(), evidence, &refreshed, NOW + 3)
            .unwrap();

        assert!(!registry.is_busy());

        assert_eq!(registry.last_snapshot_version(), Some(2));

        assert_eq!(
            registry.get(record.approval_id()).unwrap().state(),
            ApprovalState::Reconciled {
                at: NOW + 3,
                snapshot_version: 2,
                outcome: TerminalOutcome::Cancelled,
            }
        );

        // The original pre-execution snapshot is no longer
        // acceptable for future risk assessment.

        assert_eq!(
            registry.reserve(&policy, &snapshot, request(2), order, NOW + 3,),
            Err(RegistryError::SnapshotVersionRegressed)
        );
    }

    #[test]
    fn rejects_conflicting_snapshot_version() {
        let (policy, mut snapshot, order) = fixture();

        let mut registry = registry();

        registry
            .reserve(&policy, &snapshot, request(1), order.clone(), NOW)
            .unwrap();

        registry.cancel_unconsumed("approval-1", NOW + 1).unwrap();

        snapshot.available_usd_cents += 1;

        assert_eq!(
            registry.reserve(&policy, &snapshot, request(2), order, NOW + 1,),
            Err(RegistryError::SnapshotVersionConflict)
        );
    }

    #[test]
    fn rejects_conflicting_policy_version() {
        let (mut policy, snapshot, order) = fixture();

        let mut registry = registry();

        registry
            .reserve(&policy, &snapshot, request(1), order.clone(), NOW)
            .unwrap();

        registry.cancel_unconsumed("approval-1", NOW + 1).unwrap();

        policy.fee_buffer_bps += 1;

        assert_eq!(
            registry.reserve(&policy, &snapshot, request(2), order, NOW + 1,),
            Err(RegistryError::PolicyVersionConflict)
        );
    }

    #[test]
    fn registry_capacity_retains_terminal_records() {
        let (policy, snapshot, order) = fixture();

        let mut registry = ApprovalRegistry::new(PORTFOLIO, 1).unwrap();

        registry
            .reserve(&policy, &snapshot, request(1), order.clone(), NOW)
            .unwrap();

        registry.cancel_unconsumed("approval-1", NOW + 1).unwrap();

        assert_eq!(
            registry.reserve(&policy, &snapshot, request(2), order, NOW + 1,),
            Err(RegistryError::RegistryFull)
        );

        assert_eq!(registry.len(), 1);

        assert!(!registry.is_busy());
    }

    #[test]
    fn rejects_clock_regression() {
        let (policy, snapshot, order) = fixture();

        let mut registry = registry();

        registry
            .reserve(&policy, &snapshot, request(1), order, NOW)
            .unwrap();

        assert_eq!(
            registry.cancel_unconsumed("approval-1", NOW - 1,),
            Err(RegistryError::ClockRegression)
        );

        assert!(registry.is_busy());
    }
}

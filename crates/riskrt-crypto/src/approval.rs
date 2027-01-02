//! Stateful crypto risk approval records.
//!
//! Approval records describe local risk authorization state.
//! They are not cryptographically authenticated execution permits.

pub mod btc_quote;

use crate::reservation::Reservation;
use crate::{Assessment, SpotOrder};

pub const MAX_APPROVAL_LIFETIME_SECONDS: u64 = 300;

pub const MAX_IDENTIFIER_LENGTH: usize = 64;

/// Requested approval identity.
///
/// The integration adapter must obtain the fingerprint and order
/// identity from the same immutable execution intent that produced
/// the normalized SpotOrder.
///
/// This crate does not independently calculate execution fingerprints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub approval_id: String,

    pub client_order_id: String,

    pub proposal_id: String,

    pub leg_id: String,

    /// Canonical lowercase hexadecimal SHA-256 fingerprint.
    pub fingerprint: String,

    /// Requested exclusive expiry timestamp in Unix seconds.
    pub requested_expires_at: u64,
}

impl ApprovalRequest {
    pub(crate) fn valid_identity(&self) -> bool {
        valid_identifier(&self.approval_id)
            && valid_identifier(&self.client_order_id)
            && valid_identifier(&self.proposal_id)
            && valid_identifier(&self.leg_id)
            && valid_fingerprint(&self.fingerprint)
    }
}

pub(crate) fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IDENTIFIER_LENGTH
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

fn valid_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

/// Terminal outcome established by trusted reconciliation.
///
/// Submission uncertainty is deliberately not a terminal outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalOutcome {
    Filled,

    Cancelled,

    Rejected,

    Expired,

    /// The execution subsystem has established that no order
    /// was transmitted.
    NotSubmitted,
}

/// Approval lifecycle.
///
/// A consumed approval continues to reserve portfolio capacity
/// until terminal reconciliation establishes the final outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalState {
    Reserved,

    Consumed {
        at: u64,
    },

    CancelledBeforeConsume {
        at: u64,
    },

    ExpiredBeforeConsume {
        at: u64,
    },

    Reconciled {
        at: u64,
        snapshot_version: u64,
        outcome: TerminalOutcome,
    },
}

impl ApprovalState {
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Reserved | Self::Consumed { .. })
    }

    pub const fn is_terminal(self) -> bool {
        !self.is_active()
    }
}

/// Evidence supplied by a trusted execution reconciler.
///
/// The caller must independently establish that the terminal
/// outcome belongs to the exact consumed execution intent.
///
/// Constructing this structure does not authenticate that evidence.
#[derive(Debug, Clone, Copy)]
pub struct TerminalEvidence<'a> {
    pub client_order_id: &'a str,

    pub fingerprint: &'a str,

    pub outcome: TerminalOutcome,

    /// Timestamp at which the terminal outcome was established.
    pub terminal_at: u64,
}

/// Immutable approval metadata with registry-controlled state.
///
/// External consumers may inspect records but cannot change
/// their lifecycle state through the public interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRecord {
    request: ApprovalRequest,

    order: SpotOrder,

    assessment: Assessment,

    reservation: Reservation,

    issued_at: u64,

    expires_at: u64,

    state: ApprovalState,
}

impl ApprovalRecord {
    pub(crate) fn new(
        request: ApprovalRequest,
        order: SpotOrder,
        assessment: Assessment,
        issued_at: u64,
        expires_at: u64,
    ) -> Self {
        let reservation = Reservation::from_assessment(&order, &assessment);

        Self {
            request,
            order,
            assessment,
            reservation,
            issued_at,
            expires_at,
            state: ApprovalState::Reserved,
        }
    }

    pub fn request(&self) -> &ApprovalRequest {
        &self.request
    }

    pub fn approval_id(&self) -> &str {
        &self.request.approval_id
    }

    pub fn client_order_id(&self) -> &str {
        &self.request.client_order_id
    }

    pub fn fingerprint(&self) -> &str {
        &self.request.fingerprint
    }

    pub fn order(&self) -> &SpotOrder {
        &self.order
    }

    pub fn assessment(&self) -> &Assessment {
        &self.assessment
    }

    pub fn reservation(&self) -> &Reservation {
        &self.reservation
    }

    pub const fn issued_at(&self) -> u64 {
        self.issued_at
    }

    pub const fn expires_at(&self) -> u64 {
        self.expires_at
    }

    pub const fn state(&self) -> ApprovalState {
        self.state
    }

    pub const fn is_expired(&self, now: u64) -> bool {
        now >= self.expires_at
    }

    pub(crate) fn set_state(&mut self, state: ApprovalState) {
        self.state = state;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> ApprovalRequest {
        ApprovalRequest {
            approval_id: "approval-1".to_owned(),
            client_order_id: "order-1".to_owned(),
            proposal_id: "proposal-1".to_owned(),
            leg_id: "spot-leg".to_owned(),
            fingerprint: "a".repeat(64),
            requested_expires_at: 1_030,
        }
    }

    #[test]
    fn accepts_valid_approval_identity() {
        assert!(request().valid_identity());
    }

    #[test]
    fn rejects_invalid_approval_identity() {
        let mut value = request();

        value.approval_id.clear();

        assert!(!value.valid_identity());

        value.approval_id = "invalid id".to_owned();

        assert!(!value.valid_identity());

        value.approval_id = "a".repeat(65);

        assert!(!value.valid_identity());
    }

    #[test]
    fn rejects_invalid_fingerprint() {
        let mut value = request();

        value.fingerprint = "a".repeat(63);

        assert!(!value.valid_identity());

        value.fingerprint = "A".repeat(64);

        assert!(!value.valid_identity());

        value.fingerprint = "z".repeat(64);

        assert!(!value.valid_identity());
    }

    #[test]
    fn identifies_active_and_terminal_states() {
        assert!(ApprovalState::Reserved.is_active());

        assert!(ApprovalState::Consumed { at: 1_000 }.is_active());

        assert!(ApprovalState::CancelledBeforeConsume { at: 1_000 }.is_terminal());

        assert!(
            ApprovalState::Reconciled {
                at: 1_005,
                snapshot_version: 2,
                outcome: TerminalOutcome::Filled,
            }
            .is_terminal()
        );
    }
}

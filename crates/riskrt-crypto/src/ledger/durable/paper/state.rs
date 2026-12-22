//! Authoritative combined paper approval and ledger state.

use std::collections::BTreeMap;

use crate::Policy;

use super::super::super::SpotLedger;
use super::super::HaltReason;

use super::{PaperApproval, PaperError, PaperGenesis, PaperStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PaperState {
    pub(super) ledger: SpotLedger,

    pub(super) policy: Policy,

    pub(super) approvals: BTreeMap<String, PaperApproval>,

    pub(super) last_market_sequence: u64,

    pub(super) last_event_at: u64,

    pub(super) halt_reason: Option<HaltReason>,
}

impl PaperState {
    pub(super) fn new(genesis: PaperGenesis) -> Result<Self, PaperError> {
        let policy = genesis.policy;

        if policy.version == 0
            || policy.max_age_seconds == 0
            || policy.max_price_deviation_bps > 10_000
            || policy.fee_buffer_bps > 10_000
            || policy.max_gross_position_cents == 0
            || policy.portfolio_id != genesis.ledger.scope.portfolio_id
            || policy.products.len() != genesis.ledger.products.len()
        {
            return Err(PaperError::InvalidGenesis);
        }

        for (&asset, limits) in &policy.products {
            if genesis.ledger.products.get(&asset) != Some(&limits.units)
                || limits.max_order_lots == 0
                || limits.max_order_cents == 0
                || limits.max_position_cents == 0
            {
                return Err(PaperError::InvalidGenesis);
            }
        }

        let ledger = genesis.ledger.build()?;

        let state = Self {
            ledger,
            policy,
            approvals: BTreeMap::new(),
            last_market_sequence: 0,
            last_event_at: 0,
            halt_reason: None,
        };

        state.validate()?;

        Ok(state)
    }

    pub(super) fn halt(&mut self, reason: HaltReason) {
        if self.halt_reason.is_none() {
            self.halt_reason = Some(reason);
        }

        self.ledger.reconciliation_required = true;
    }

    pub(super) fn validate(&self) -> Result<(), PaperError> {
        let view = self.ledger.view()?;

        if view.reconciliation_required != self.halt_reason.is_some() {
            return Err(PaperError::InvariantViolation);
        }

        let mut open = self
            .approvals
            .values()
            .filter(|approval| approval.terminal.is_none());

        let expected_active = open
            .next()
            .map(|approval| approval.admission.intent.order.client_order_id.as_str());

        if open.next().is_some() || expected_active != view.active_order_id.as_deref() {
            return Err(PaperError::InvariantViolation);
        }

        Ok(())
    }

    pub(super) fn status(&self, last_sequence: u64) -> Result<PaperStatus, PaperError> {
        self.validate()?;

        Ok(PaperStatus {
            last_sequence,

            policy_version: self.policy.version,

            last_market_sequence: self.last_market_sequence,

            last_event_at: self.last_event_at,

            approval_count: self.approvals.len(),

            halt_reason: self.halt_reason,

            ledger: self.ledger.view()?,
        })
    }
}

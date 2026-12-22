//! Correlated execution and terminal evidence handling.

use crate::approval::TerminalOutcome;

use super::super::super::{FillReceipt, LedgerFill, LedgerTerminalEvidence, TerminalReceipt};

use super::super::HaltReason;

use super::state::PaperState;

use super::PaperError;

impl PaperState {
    pub(super) fn apply_fill(&mut self, fill: LedgerFill) -> Result<FillReceipt, PaperError> {
        let result = self.fill_checked(fill);

        if result.is_err() {
            self.halt(HaltReason::FillRejected);
        }

        result
    }

    fn fill_checked(&mut self, fill: LedgerFill) -> Result<FillReceipt, PaperError> {
        let approval = self
            .approvals
            .values_mut()
            .find(|record| record.admission.intent.order.client_order_id == fill.client_order_id)
            .ok_or(PaperError::UnknownApproval)?;

        let order = &approval.admission.intent.order;

        if order.scope != fill.scope || order.fingerprint != fill.fingerprint {
            return Err(PaperError::IntentMismatch);
        }

        let consumed_at = approval.consumed_at.ok_or(PaperError::NotConsumed)?;

        if fill.executed_at < consumed_at {
            return Err(PaperError::InvalidEvidence);
        }

        let executed_at = fill.executed_at;

        // The ledger validates exact quantities, prices,
        // execution identity, fee budgets, and cumulative
        // accounting. Historical duplicates remain valid.
        let receipt = self.ledger.apply_fill(fill)?;

        approval.latest_fill_at = Some(approval.latest_fill_at.unwrap_or(0).max(executed_at));

        self.last_event_at = self.last_event_at.max(executed_at);

        Ok(receipt)
    }

    pub(super) fn reconcile_terminal(
        &mut self,
        evidence: LedgerTerminalEvidence,
    ) -> Result<TerminalReceipt, PaperError> {
        let result = self.terminal_checked(evidence);

        if result.is_err() {
            self.halt(HaltReason::TerminalRejected);
        }

        result
    }

    fn terminal_checked(
        &mut self,
        evidence: LedgerTerminalEvidence,
    ) -> Result<TerminalReceipt, PaperError> {
        let approval = self
            .approvals
            .values_mut()
            .find(|record| {
                record.admission.intent.order.client_order_id == evidence.client_order_id
            })
            .ok_or(PaperError::UnknownApproval)?;

        let order = &approval.admission.intent.order;

        if order.scope != evidence.scope || order.fingerprint != evidence.fingerprint {
            return Err(PaperError::IntentMismatch);
        }

        if let Some(previous) = &approval.terminal {
            if previous != &evidence {
                return Err(PaperError::InvalidEvidence);
            }

            // An exact terminal duplicate is resolved by
            // the ledger's historical receipt.
            return Ok(self.ledger.reconcile_terminal(evidence)?);
        }

        let earliest_terminal = approval
            .consumed_at
            .unwrap_or(approval.admission.assessment.assessed_at)
            .max(approval.latest_fill_at.unwrap_or(0));

        if evidence.terminal_at < earliest_terminal {
            return Err(PaperError::InvalidEvidence);
        }

        // An unconsumed reservation can only close as
        // NotSubmitted. The controlled paper execution
        // contract prohibits submission before consume.
        if approval.consumed_at.is_none() && evidence.outcome != TerminalOutcome::NotSubmitted {
            return Err(PaperError::NotConsumed);
        }

        let receipt = self.ledger.reconcile_terminal(evidence.clone())?;

        self.last_event_at = self.last_event_at.max(evidence.terminal_at);

        approval.terminal = Some(evidence);

        Ok(receipt)
    }
}

//! Terminal execution reconciliation.
//!
//! Terminal status alone is insufficient. Cumulative
//! execution quantities, quote amounts and fees must agree
//! with the ledger's previously applied evidence.

use crate::approval::TerminalOutcome;

use super::model::valid_id;

use super::{LedgerError, LedgerHold, LedgerTerminalEvidence, SpotLedger, TerminalReceipt};

impl SpotLedger {
    /// Apply independently established terminal evidence.
    ///
    /// Release only the remaining unused accounting hold.
    /// Previously booked fills remain in the portfolio.
    ///
    /// Existing discrepancies are not silently cleared.
    pub fn reconcile_terminal(
        &mut self,
        evidence: LedgerTerminalEvidence,
    ) -> Result<TerminalReceipt, LedgerError> {
        let result = self.reconcile_terminal_checked(evidence);

        if result.is_err() {
            self.reconciliation_required = true;
        }

        result
    }

    fn reconcile_terminal_checked(
        &mut self,
        evidence: LedgerTerminalEvidence,
    ) -> Result<TerminalReceipt, LedgerError> {
        if evidence.scope != self.scope {
            return Err(LedgerError::ScopeMismatch);
        }

        if !valid_id(&evidence.terminal_id) || evidence.terminal_at == 0 {
            return Err(LedgerError::InvalidEvidence);
        }

        if let Some((existing, receipt)) = self.terminals.get(&evidence.terminal_id) {
            if existing == &evidence {
                return Ok(receipt.clone());
            }

            return Err(LedgerError::EvidenceConflict);
        }

        if self.terminals.len() >= self.history_capacity {
            return Err(LedgerError::CapacityExceeded);
        }

        let entry = self
            .orders
            .get(&evidence.client_order_id)
            .ok_or(LedgerError::UnknownOrder)?;

        if self.active_order.as_deref() != Some(evidence.client_order_id.as_str()) {
            return Err(LedgerError::OrderNotActive);
        }

        let order = entry.order.clone();

        let previous = entry.progress;

        if evidence.fingerprint != order.fingerprint {
            return Err(LedgerError::InvalidEvidence);
        }

        if evidence.cumulative_filled_lots != previous.filled_lots
            || evidence.cumulative_quote_usd_atoms != previous.cumulative_quote_usd_atoms
            || evidence.cumulative_fee_usd_atoms != previous.cumulative_fee_usd_atoms
        {
            return Err(LedgerError::TerminalMismatch);
        }

        let valid_outcome = match evidence.outcome {
            TerminalOutcome::Filled => previous.filled_lots == order.lots,

            TerminalOutcome::Cancelled | TerminalOutcome::Expired => {
                previous.filled_lots < order.lots
            }

            TerminalOutcome::Rejected | TerminalOutcome::NotSubmitted => previous.filled_lots == 0,
        };

        if !valid_outcome {
            return Err(LedgerError::TerminalMismatch);
        }

        let released_hold = previous.hold;

        let mut progress = previous;

        progress.hold = LedgerHold::default();

        let inventory = self
            .balances
            .get(&order.asset)
            .copied()
            .ok_or(LedgerError::UnknownProduct)?;

        let version = self.next_version()?;

        let receipt = TerminalReceipt {
            version,

            client_order_id: evidence.client_order_id.clone(),

            terminal_id: evidence.terminal_id.clone(),

            outcome: evidence.outcome,

            progress,

            released_hold,

            cash_usd_atoms: self.cash_usd_atoms,

            position_atoms: inventory,
        };

        let entry = self
            .orders
            .get_mut(&evidence.client_order_id)
            .ok_or(LedgerError::InvariantViolation)?;

        entry.progress = progress;

        self.active_order = None;

        self.version = version;

        self.terminals
            .insert(evidence.terminal_id.clone(), (evidence, receipt.clone()));

        Ok(receipt)
    }
}

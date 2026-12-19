//! Checked fill and fee application.
//!
//! All candidate monetary values are calculated before
//! publishing changes to the ledger.

use crate::Side;

use super::amount::{base_atoms, exact_quote_atoms};

use super::model::valid_id;

use super::reservation::remaining_hold;

use super::{FillReceipt, LedgerError, LedgerFill, OrderProgress, SpotLedger};

impl SpotLedger {
    /// Apply independently established execution evidence.
    ///
    /// Identical duplicate evidence returns the original receipt.
    ///
    /// Invalid or conflicting evidence sets a reconciliation latch.
    /// Existing order monitoring and reconciliation may continue,
    /// but new reservations remain blocked.
    pub fn apply_fill(&mut self, fill: LedgerFill) -> Result<FillReceipt, LedgerError> {
        let result = self.apply_fill_checked(fill);

        if result.is_err() {
            self.reconciliation_required = true;
        }

        result
    }

    fn apply_fill_checked(&mut self, fill: LedgerFill) -> Result<FillReceipt, LedgerError> {
        if fill.scope != self.scope {
            return Err(LedgerError::ScopeMismatch);
        }

        if !valid_id(&fill.execution_id) || fill.executed_at == 0 {
            return Err(LedgerError::InvalidEvidence);
        }

        // Deduplicate before requiring an active order.
        // A historical fill may be redelivered after closure.

        if let Some((existing, receipt)) = self.fills.get(&fill.execution_id) {
            if existing == &fill {
                return Ok(receipt.clone());
            }

            return Err(LedgerError::EvidenceConflict);
        }

        if self.fills.len() >= self.history_capacity {
            return Err(LedgerError::CapacityExceeded);
        }

        let entry = self
            .orders
            .get(&fill.client_order_id)
            .ok_or(LedgerError::UnknownOrder)?;

        if self.active_order.as_deref() != Some(fill.client_order_id.as_str()) {
            return Err(LedgerError::OrderNotActive);
        }

        let order = entry.order.clone();

        let previous = entry.progress;

        if fill.fingerprint != order.fingerprint
            || fill.asset != order.asset
            || fill.side != order.side
        {
            return Err(LedgerError::InvalidEvidence);
        }

        if fill.units != order.units {
            return Err(LedgerError::UnitsMismatch);
        }

        if fill.lots == 0 || fill.fill_ticks == 0 {
            return Err(LedgerError::InvalidEvidence);
        }

        match order.side {
            Side::Buy if fill.fill_ticks > order.limit_ticks => {
                return Err(LedgerError::PriceLimit);
            }

            Side::Sell if fill.fill_ticks < order.limit_ticks => {
                return Err(LedgerError::PriceLimit);
            }

            _ => {}
        }

        let expected_quote = exact_quote_atoms(fill.lots, fill.fill_ticks, fill.units)?;

        if fill.quote_usd_atoms != expected_quote {
            return Err(LedgerError::AmountMismatch);
        }

        let filled_lots = previous
            .filled_lots
            .checked_add(fill.lots)
            .ok_or(LedgerError::ArithmeticOverflow)?;

        if filled_lots > order.lots {
            return Err(LedgerError::Overfill);
        }

        let cumulative_quote = previous
            .cumulative_quote_usd_atoms
            .checked_add(fill.quote_usd_atoms)
            .ok_or(LedgerError::ArithmeticOverflow)?;

        let cumulative_fee = previous
            .cumulative_fee_usd_atoms
            .checked_add(fill.fee_usd_atoms)
            .ok_or(LedgerError::ArithmeticOverflow)?;

        let next_hold = remaining_hold(&order, filled_lots, cumulative_fee)?;

        let current_inventory = self
            .balances
            .get(&order.asset)
            .copied()
            .ok_or(LedgerError::UnknownProduct)?;

        let filled_base_atoms = base_atoms(fill.lots, fill.units)?;

        // Calculate candidate settled balances.

        let (cash, inventory) = match order.side {
            Side::Buy => {
                let total_cost = fill
                    .quote_usd_atoms
                    .checked_add(fill.fee_usd_atoms)
                    .ok_or(LedgerError::ArithmeticOverflow)?;

                let cash = self
                    .cash_usd_atoms
                    .checked_sub(total_cost)
                    .ok_or(LedgerError::InsufficientCash)?;

                let inventory = current_inventory
                    .checked_add(filled_base_atoms)
                    .ok_or(LedgerError::ArithmeticOverflow)?;

                (cash, inventory)
            }

            Side::Sell => {
                let inventory = current_inventory
                    .checked_sub(filled_base_atoms)
                    .ok_or(LedgerError::InsufficientInventory)?;

                let cash = self
                    .cash_usd_atoms
                    .checked_add(fill.quote_usd_atoms)
                    .ok_or(LedgerError::ArithmeticOverflow)?
                    .checked_sub(fill.fee_usd_atoms)
                    .ok_or(LedgerError::InsufficientCash)?;

                (cash, inventory)
            }
        };

        // Ensure the remaining order is still covered.

        if cash < next_hold.held_usd_atoms {
            return Err(LedgerError::InsufficientCash);
        }

        if inventory < next_hold.held_base_atoms {
            return Err(LedgerError::InsufficientInventory);
        }

        let version = self.next_version()?;

        let progress = OrderProgress {
            filled_lots,

            cumulative_quote_usd_atoms: cumulative_quote,

            cumulative_fee_usd_atoms: cumulative_fee,

            hold: next_hold,
        };

        let receipt = FillReceipt {
            version,

            client_order_id: fill.client_order_id.clone(),

            execution_id: fill.execution_id.clone(),

            progress,

            cash_usd_atoms: cash,

            position_atoms: inventory,
        };

        // All fallible financial calculations succeeded.
        // Publish the coordinated in-memory transition.

        let entry = self
            .orders
            .get_mut(&fill.client_order_id)
            .ok_or(LedgerError::InvariantViolation)?;

        entry.progress = progress;

        self.cash_usd_atoms = cash;

        self.balances.insert(order.asset, inventory);

        self.version = version;

        self.fills
            .insert(fill.execution_id.clone(), (fill, receipt.clone()));

        Ok(receipt)
    }
}

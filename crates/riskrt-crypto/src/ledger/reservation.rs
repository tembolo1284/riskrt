//! Cash and inventory reservation accounting.
//!
//! These holds are accounting commitments for an offline
//! paper order. They are not risk approval issuance.

use super::amount::{base_atoms, quote_atoms_ceil};

use super::{
    LedgerError, LedgerHold, LedgerOrder, OrderEntry, OrderProgress, ReserveReceipt, SpotLedger,
};

use crate::Side;

pub(super) fn remaining_hold(
    order: &LedgerOrder,
    filled_lots: u64,
    cumulative_fee_usd_atoms: u128,
) -> Result<LedgerHold, LedgerError> {
    let remaining_lots = order
        .lots
        .checked_sub(filled_lots)
        .ok_or(LedgerError::Overfill)?;

    let remaining_fee = order
        .max_fee_usd_atoms
        .checked_sub(cumulative_fee_usd_atoms)
        .ok_or(LedgerError::FeeBudgetExceeded)?;

    match order.side {
        Side::Buy => {
            let remaining_quote = quote_atoms_ceil(remaining_lots, order.limit_ticks, order.units)?;

            let held_usd_atoms = remaining_quote
                .checked_add(remaining_fee)
                .ok_or(LedgerError::ArithmeticOverflow)?;

            Ok(LedgerHold {
                remaining_lots,
                held_usd_atoms,
                held_base_atoms: 0,
            })
        }

        Side::Sell => {
            let held_base_atoms = base_atoms(remaining_lots, order.units)?;

            Ok(LedgerHold {
                remaining_lots,
                held_usd_atoms: remaining_fee,
                held_base_atoms,
            })
        }
    }
}

impl SpotLedger {
    /// Reserve accounting resources for an immutable paper order.
    ///
    /// The caller remains responsible for independent
    /// pre-trade assessment and approval.
    ///
    /// Exact duplicate requests return the original receipt.
    pub fn reserve(&mut self, order: LedgerOrder) -> Result<ReserveReceipt, LedgerError> {
        if order.scope != self.scope {
            return Err(LedgerError::ScopeMismatch);
        }

        if !order.valid_identity() {
            return Err(LedgerError::InvalidIdentity);
        }

        if let Some(existing) = self.orders.get(&order.client_order_id) {
            if existing.order == order {
                return Ok(existing.reserve_receipt.clone());
            }

            self.reconciliation_required = true;

            return Err(LedgerError::EvidenceConflict);
        }

        if self.reconciliation_required {
            return Err(LedgerError::ReconciliationRequired);
        }

        if self.active_order.is_some() {
            return Err(LedgerError::ActiveOrder);
        }

        if self.orders.len() >= self.history_capacity {
            return Err(LedgerError::CapacityExceeded);
        }

        if self.orders.values().any(|entry| {
            entry.order.approval_id == order.approval_id
                || entry.order.fingerprint == order.fingerprint
        }) {
            return Err(LedgerError::DuplicateIdentity);
        }

        let product = self
            .products
            .get(&order.asset)
            .ok_or(LedgerError::UnknownProduct)?;

        if *product != order.units {
            return Err(LedgerError::UnitsMismatch);
        }

        if order.lots == 0 || order.limit_ticks == 0 {
            return Err(LedgerError::InvalidOrder);
        }

        let hold = remaining_hold(&order, 0, 0)?;

        let inventory = self
            .balances
            .get(&order.asset)
            .copied()
            .ok_or(LedgerError::UnknownProduct)?;

        if hold.held_usd_atoms > self.cash_usd_atoms {
            return Err(LedgerError::InsufficientCash);
        }

        if hold.held_base_atoms > inventory {
            return Err(LedgerError::InsufficientInventory);
        }

        let version = self.next_version()?;

        let receipt = ReserveReceipt {
            version,
            client_order_id: order.client_order_id.clone(),
            hold,
        };

        let order_id = order.client_order_id.clone();

        self.orders.insert(
            order_id.clone(),
            OrderEntry {
                order,
                reserve_receipt: receipt.clone(),
                progress: OrderProgress {
                    hold,
                    ..OrderProgress::default()
                },
            },
        );

        self.active_order = Some(order_id);

        self.version = version;

        Ok(receipt)
    }
}

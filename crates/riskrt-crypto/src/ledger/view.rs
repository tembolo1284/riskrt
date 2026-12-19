//! Read-only portfolio accounting and risk projections.
//!
//! These views report ledger balances and accounting holds.
//! They do not establish fresh venue reconciliation or
//! independent market-data validity.

use std::collections::BTreeMap;

use crate::{Asset, Units};

use super::{LedgerError, LedgerHold, LedgerScope, SpotLedger, USD_ATOMS_PER_CENT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerAssetView {
    pub units: Units,

    pub position_atoms: u128,

    pub held_atoms: u128,

    pub available_atoms: u128,

    /// Conservative position quantity for exposure.
    pub risk_position_lots: u64,

    /// Conservative available inventory for admission.
    pub risk_available_lots: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerView {
    pub scope: LedgerScope,

    pub version: u64,

    pub cash_usd_atoms: u128,

    pub held_usd_atoms: u128,

    pub available_usd_atoms: u128,

    /// Available USD rounded downward to risk cents.
    pub risk_available_usd_cents: u128,

    pub active_order_id: Option<String>,

    pub active_hold: Option<LedgerHold>,

    pub reconciliation_required: bool,

    pub assets: BTreeMap<Asset, LedgerAssetView>,
}

impl LedgerView {
    pub fn is_idle(&self) -> bool {
        self.active_order_id.is_none()
    }

    pub fn asset(&self, asset: Asset) -> Option<&LedgerAssetView> {
        self.assets.get(&asset)
    }
}

impl SpotLedger {
    pub fn view(&self) -> Result<LedgerView, LedgerError> {
        let active = match self.active_order.as_ref() {
            Some(order_id) => Some(
                self.orders
                    .get(order_id)
                    .ok_or(LedgerError::InvariantViolation)?,
            ),

            None => None,
        };

        let active_hold = active.map(|entry| entry.progress.hold);

        let held_usd_atoms = active_hold.map_or(0, |hold| hold.held_usd_atoms);

        let available_usd_atoms = self
            .cash_usd_atoms
            .checked_sub(held_usd_atoms)
            .ok_or(LedgerError::InvariantViolation)?;

        let risk_available_usd_cents = available_usd_atoms / USD_ATOMS_PER_CENT;

        let mut assets = BTreeMap::new();

        for (&asset, &units) in &self.products {
            let position_atoms = self
                .balances
                .get(&asset)
                .copied()
                .ok_or(LedgerError::InvariantViolation)?;

            let held_atoms = active
                .filter(|entry| entry.order.asset == asset)
                .map_or(0, |entry| entry.progress.hold.held_base_atoms);

            let available_atoms = position_atoms
                .checked_sub(held_atoms)
                .ok_or(LedgerError::InvariantViolation)?;

            let lot_atoms = u128::from(units.quantity_atoms);

            let risk_position_lots = u64::try_from(position_atoms.div_ceil(lot_atoms))
                .map_err(|_| LedgerError::ArithmeticOverflow)?;

            let risk_available_lots = u64::try_from(available_atoms / lot_atoms)
                .map_err(|_| LedgerError::ArithmeticOverflow)?;

            assets.insert(
                asset,
                LedgerAssetView {
                    units,

                    position_atoms,

                    held_atoms,

                    available_atoms,

                    risk_position_lots,

                    risk_available_lots,
                },
            );
        }

        Ok(LedgerView {
            scope: self.scope.clone(),

            version: self.version,

            cash_usd_atoms: self.cash_usd_atoms,

            held_usd_atoms,

            available_usd_atoms,

            risk_available_usd_cents,

            active_order_id: self.active_order.clone(),

            active_hold,

            reconciliation_required: self.reconciliation_required,

            assets,
        })
    }
}

//! Exact, single-owner spot portfolio accounting.
//!
//! This initial implementation is paper-only and in-memory.
//! It does not independently authorize execution or replace
//! the existing durable risk approval registry.
//!
//! Accounting and reservation changes are applied together
//! through checked state transitions.

mod amount;
mod apply;
mod model;
mod reconcile;
mod reservation;
mod view;

pub mod durable;

use std::collections::BTreeMap;

use crate::{Asset, Units};

pub use amount::{USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR, USD_SCALE, exact_quote_atoms};

pub use model::*;

pub use view::{LedgerAssetView, LedgerView};

#[derive(Debug, Clone, PartialEq, Eq)]
struct OrderEntry {
    order: LedgerOrder,
    reserve_receipt: ReserveReceipt,
    progress: OrderProgress,
}

/// Single-owner paper portfolio ledger.
///
/// All mutations require exclusive mutable access.
/// Durable persistence and distributed ownership are
/// separate integration responsibilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotLedger {
    scope: LedgerScope,

    version: u64,

    cash_usd_atoms: u128,

    products: BTreeMap<Asset, Units>,

    balances: BTreeMap<Asset, u128>,

    active_order: Option<String>,

    orders: BTreeMap<String, OrderEntry>,

    fills: BTreeMap<String, (LedgerFill, FillReceipt)>,

    terminals: BTreeMap<String, (LedgerTerminalEvidence, TerminalReceipt)>,

    reconciliation_required: bool,

    history_capacity: usize,
}

impl SpotLedger {
    /// Initialize a complete synthetic paper portfolio.
    ///
    /// Starting cash represents total settled cash, not
    /// venue available cash already reduced by external holds.
    ///
    /// Initial positions are expressed in atomic base units
    /// at each configured product's quantity scale.
    pub fn new(
        scope: LedgerScope,
        cash_usd_atoms: u128,
        products: BTreeMap<Asset, Units>,
        balances: BTreeMap<Asset, u128>,
        history_capacity: usize,
    ) -> Result<Self, LedgerError> {
        if scope.environment != LedgerEnvironment::Paper {
            return Err(LedgerError::UnsupportedEnvironment);
        }

        if !scope.is_valid() {
            return Err(LedgerError::InvalidScope);
        }

        if history_capacity == 0 || products.is_empty() || products.len() != balances.len() {
            return Err(LedgerError::InvalidConfiguration);
        }

        for (asset, units) in &products {
            if !units.valid() || !balances.contains_key(asset) {
                return Err(LedgerError::InvalidConfiguration);
            }
        }

        Ok(Self {
            scope,
            version: 1,
            cash_usd_atoms,
            products,
            balances,
            active_order: None,
            orders: BTreeMap::new(),
            fills: BTreeMap::new(),
            terminals: BTreeMap::new(),
            reconciliation_required: false,
            history_capacity,
        })
    }

    pub fn scope(&self) -> &LedgerScope {
        &self.scope
    }

    pub const fn version(&self) -> u64 {
        self.version
    }

    pub const fn reconciliation_required(&self) -> bool {
        self.reconciliation_required
    }

    pub fn active_order_id(&self) -> Option<&str> {
        self.active_order.as_deref()
    }

    pub fn is_idle(&self) -> bool {
        self.active_order.is_none()
    }

    pub fn order_progress(&self, client_order_id: &str) -> Option<OrderProgress> {
        self.orders.get(client_order_id).map(|entry| entry.progress)
    }

    fn next_version(&self) -> Result<u64, LedgerError> {
        self.version
            .checked_add(1)
            .ok_or(LedgerError::ArithmeticOverflow)
    }
}

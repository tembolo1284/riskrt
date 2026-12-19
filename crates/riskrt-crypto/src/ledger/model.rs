//! Portfolio accounting domain types.

use std::fmt;

use crate::approval::TerminalOutcome;

use crate::{Asset, Side, Units};

pub(super) fn valid_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

pub(super) fn valid_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerEnvironment {
    Paper,
    Live,
}

/// Explicit destination accounting scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerScope {
    pub environment: LedgerEnvironment,

    pub venue: String,

    pub account_id: String,

    pub portfolio_id: String,
}

impl LedgerScope {
    pub fn is_valid(&self) -> bool {
        valid_id(&self.venue) && valid_id(&self.account_id) && valid_id(&self.portfolio_id)
    }
}

/// Immutable order identity and accounting constraints.
///
/// The approval and fingerprint are correlation fields.
/// Constructing this object does not establish that an
/// actual risk approval was issued or consumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerOrder {
    pub scope: LedgerScope,

    pub approval_id: String,

    pub client_order_id: String,

    pub fingerprint: String,

    pub asset: Asset,

    pub side: Side,

    pub units: Units,

    pub lots: u64,

    pub limit_ticks: u64,

    /// Maximum total fee budget in exact USD atoms.
    pub max_fee_usd_atoms: u128,
}

impl LedgerOrder {
    pub fn valid_identity(&self) -> bool {
        self.scope.is_valid()
            && valid_id(&self.approval_id)
            && valid_id(&self.client_order_id)
            && valid_fingerprint(&self.fingerprint)
    }
}

/// Normalized, independently established fill evidence.
///
/// The initial implementation supports fees denominated
/// in USD only. The adapter must reject unsupported fee
/// currencies rather than relabel them as USD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerFill {
    pub scope: LedgerScope,

    pub client_order_id: String,

    pub fingerprint: String,

    /// Stable execution identity within the ledger scope.
    pub execution_id: String,

    pub asset: Asset,

    pub side: Side,

    pub units: Units,

    pub lots: u64,

    pub fill_ticks: u64,

    /// Exact reported quote amount before fees.
    pub quote_usd_atoms: u128,

    pub fee_usd_atoms: u128,

    /// Stable execution timestamp in Unix seconds.
    pub executed_at: u64,
}

/// Remaining accounting commitments for an active order.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LedgerHold {
    pub remaining_lots: u64,

    pub held_usd_atoms: u128,

    pub held_base_atoms: u128,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OrderProgress {
    pub filled_lots: u64,

    pub cumulative_quote_usd_atoms: u128,

    pub cumulative_fee_usd_atoms: u128,

    pub hold: LedgerHold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReserveReceipt {
    pub version: u64,

    pub client_order_id: String,

    pub hold: LedgerHold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillReceipt {
    pub version: u64,

    pub client_order_id: String,

    pub execution_id: String,

    pub progress: OrderProgress,

    pub cash_usd_atoms: u128,

    pub position_atoms: u128,
}

/// Terminal evidence must establish the cumulative
/// execution and fee totals, not merely an order status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerTerminalEvidence {
    pub scope: LedgerScope,

    pub client_order_id: String,

    pub fingerprint: String,

    pub terminal_id: String,

    pub outcome: TerminalOutcome,

    pub cumulative_filled_lots: u64,

    pub cumulative_quote_usd_atoms: u128,

    pub cumulative_fee_usd_atoms: u128,

    pub terminal_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalReceipt {
    pub version: u64,

    pub client_order_id: String,

    pub terminal_id: String,

    pub outcome: TerminalOutcome,

    pub progress: OrderProgress,

    pub released_hold: LedgerHold,

    pub cash_usd_atoms: u128,

    pub position_atoms: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerError {
    InvalidScope,

    UnsupportedEnvironment,

    InvalidConfiguration,

    InvalidIdentity,

    ScopeMismatch,

    UnknownProduct,

    UnitsMismatch,

    InvalidOrder,

    InvalidEvidence,

    InsufficientCash,

    InsufficientInventory,

    ActiveOrder,

    UnknownOrder,

    OrderNotActive,

    DuplicateIdentity,

    EvidenceConflict,

    ReconciliationRequired,

    CapacityExceeded,

    PriceLimit,

    Overfill,

    FeeBudgetExceeded,

    AmountMismatch,

    NonRepresentableAmount,

    ArithmeticOverflow,

    TerminalMismatch,

    InvariantViolation,
}

impl fmt::Display for LedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for LedgerError {}

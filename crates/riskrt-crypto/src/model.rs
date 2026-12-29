use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Asset {
    Btc,
    Eth,
    Sol,
    Ada,
    Xrp,
    Link,
}

impl Asset {
    /// Every asset, in tag order. A policy, snapshot or journal names
    /// each asset at most once, so this is also the most entries one holds.
    pub const ALL: [Self; 6] = [
        Self::Btc,
        Self::Eth,
        Self::Sol,
        Self::Ada,
        Self::Xrp,
        Self::Link,
    ];

    pub const fn product(self) -> &'static str {
        match self {
            Self::Btc => "BTC-USD",
            Self::Eth => "ETH-USD",
            Self::Sol => "SOL-USD",
            Self::Ada => "ADA-USD",
            Self::Xrp => "XRP-USD",
            Self::Link => "LINK-USD",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

/// Base units per lot = quantity_atoms / 10^quantity_scale.
///
/// USD per base unit per price tick =
/// price_atoms / 10^price_scale.
///
/// Metadata must agree exactly with the venue and Pauli intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Units {
    pub quantity_atoms: u64,
    pub quantity_scale: u32,
    pub price_atoms: u64,
    pub price_scale: u32,
}

impl Units {
    pub(crate) fn valid(self) -> bool {
        self.quantity_atoms > 0
            && self.price_atoms > 0
            && self.quantity_scale <= 18
            && self.price_scale <= 18
    }
}

/// Product-specific pre-trade risk limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductLimits {
    pub units: Units,

    /// Maximum quantity for an individual order.
    pub max_order_lots: u64,

    /// Conservative order notional, in USD cents.
    pub max_order_cents: u128,

    /// Full-fill projected position exposure, in USD cents.
    pub max_position_cents: u128,
}

/// Explicit risk configuration. No permissive defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// Global risk kill switch.
    pub enabled: bool,

    /// Version of the active risk policy.
    pub version: u64,

    /// Destination portfolio covered by this policy.
    pub portfolio_id: String,

    /// Maximum permitted age of market and account evidence.
    pub max_age_seconds: u64,

    /// Maximum deviation from the reference mark, in basis points.
    pub max_price_deviation_bps: u32,

    /// Conservative fee buffer for spot purchases.
    pub fee_buffer_bps: u32,

    /// Maximum aggregate crypto position exposure in USD cents.
    pub max_gross_position_cents: u128,

    /// Explicitly enabled products and their individual limits.
    pub products: BTreeMap<Asset, ProductLimits>,
}

/// Current reconciled position and market state for an asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssetState {
    pub units: Units,

    /// Total settled inventory, including any unavailable portion.
    ///
    /// Round fractional lots UP for exposure and DOWN for
    /// available inventory.
    pub position_lots: u64,

    /// Settled inventory available for sale.
    pub available_lots: u64,

    /// Independently observed USD reference price
    /// expressed in configured price ticks.
    pub mark_ticks: u64,

    /// Unix timestamp in seconds.
    pub mark_observed_at: u64,
}

/// A reconciled portfolio and market snapshot.
///
/// The snapshot is supplied by a trusted caller. This crate does not
/// authenticate the source or communicate directly with an exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub version: u64,

    pub portfolio_id: String,

    /// Unix timestamp in seconds.
    pub observed_at: u64,

    /// Collector assertion:
    ///
    /// - Complete spot-only portfolio scope.
    /// - No unmodeled exposures.
    /// - No working or unknown orders.
    /// - No outstanding reservations.
    ///
    /// Must be false if reconciliation or completeness
    /// cannot be established.
    pub complete_and_idle: bool,

    /// Available USD, conservatively rounded down to cents.
    pub available_usd_cents: u128,

    /// Exactly one row per enabled product,
    /// including products with zero inventory.
    pub assets: BTreeMap<Asset, AssetState>,
}

/// Normalized, standalone GTC post-only limit order.
///
/// The integration adapter must establish those order
/// characteristics before constructing this value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotOrder {
    pub portfolio_id: String,

    pub asset: Asset,

    pub side: Side,

    pub units: Units,

    pub lots: u64,

    pub limit_ticks: u64,
}

/// Successful deterministic risk assessment.
///
/// This represents evidence that an order passed the configured
/// risk checks. It is not an authenticated execution approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assessment {
    pub policy_version: u64,

    pub snapshot_version: u64,

    pub assessed_at: u64,

    /// Exclusive expiry for this evidence, not an order lifetime.
    pub valid_until: u64,

    /// Order notional at the actual limit price.
    pub limit_notional_cents: u128,

    /// Order notional valued conservatively for risk purposes.
    pub conservative_order_cents: u128,

    /// Required USD balance, including configured fee buffer.
    pub required_usd_cents: u128,

    /// Projected inventory assuming complete execution.
    pub projected_position_lots: u64,

    /// Projected exposure for the requested asset.
    pub projected_position_cents: u128,

    /// Aggregate projected cryptocurrency exposure.
    pub projected_gross_cents: u128,
}

/// Stable rejection reasons for pre-trade risk assessment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    Disabled,
    InvalidPolicy,
    WrongPortfolio,
    InvalidSnapshot,
    UnreconciledOrBusy,
    FutureEvidence,
    StaleEvidence,
    UnsupportedProduct,
    UnitsMismatch,
    InvalidOrder,
    QuantityLimit,
    PriceCollar,
    OrderNotionalLimit,
    InsufficientUsd,
    InsufficientInventory,
    PositionLimit(Asset),
    GrossPositionLimit,
    ArithmeticOverflow,
}

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Reject {}

//! Exact marked exposure calculations for spot inventory.
//!
//! All monetary values are denominated in USD cents.
//! Exposure is rounded conservatively upward.
//!
//! This module does not calculate execution prices,
//! unrealized P&L, margin or authenticated risk approvals.

use crate::math::notional;

use crate::{Asset, AssetState, Reject, Units};

/// Marked exposure for one settled spot position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssetExposure {
    pub asset: Asset,

    pub units: Units,

    /// Total settled inventory.
    pub position_lots: u64,

    /// Settled inventory available for sale.
    pub available_lots: u64,

    /// Settled inventory currently unavailable for sale.
    pub unavailable_lots: u64,

    /// Independent market reference price.
    pub mark_ticks: u64,

    pub mark_observed_at: u64,

    /// Marked position exposure, rounded upward.
    pub marked_position_cents: u128,
}

impl AssetExposure {
    pub const fn is_flat(&self) -> bool {
        self.position_lots == 0
    }
}

/// Calculate the conservative marked exposure of a settled
/// spot position.
///
/// This function validates the position's local structure.
/// Portfolio completeness, market freshness and agreement
/// with product policy are validated separately.
pub fn marked_exposure(asset: Asset, state: &AssetState) -> Result<AssetExposure, Reject> {
    if !state.units.valid() || state.mark_ticks == 0 || state.available_lots > state.position_lots {
        return Err(Reject::InvalidSnapshot);
    }

    let unavailable_lots = state.position_lots - state.available_lots;

    let marked_position_cents = notional(state.position_lots, state.mark_ticks, state.units)?;

    Ok(AssetExposure {
        asset,

        units: state.units,

        position_lots: state.position_lots,

        available_lots: state.available_lots,

        unavailable_lots,

        mark_ticks: state.mark_ticks,

        mark_observed_at: state.mark_observed_at,

        marked_position_cents,
    })
}

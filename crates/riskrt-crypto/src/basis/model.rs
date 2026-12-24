use std::collections::BTreeMap;

use crate::{
    Asset,
    AssetState,
    LinearContractSpec,
    LinearExposure,
    LinearInstrumentId,
    LinearMark,
    LinearPosition,
    Units,
};

pub const BASE_SCALE: u32 = 18;

/// Explicit universe for a single portfolio,
/// including flat contracts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasisUniverse {
    pub version: u64,

    pub portfolio_id: String,

    pub max_age_seconds: u64,

    pub spot: BTreeMap<Asset, Units>,

    pub linear: BTreeMap<
        LinearInstrumentId,
        LinearContractSpec,
    >,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearHolding {
    pub position: LinearPosition,

    pub mark: LinearMark,
}

/// Caller-supplied reconciled snapshot.
///
/// Collateral is a separate USD pool, not spot inventory
/// value or assumed proceeds from sales.
///
/// The caller must ensure the pool is not also budgeted
/// for spot buys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasisSnapshot {
    pub portfolio_id: String,

    pub version: u64,

    pub observed_at: u64,

    pub complete_and_idle: bool,

    pub collateral_cents: u128,

    pub spot: BTreeMap<Asset, AssetState>,

    pub linear: BTreeMap<
        LinearInstrumentId,
        LinearHolding,
    >,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetBasisRisk {
    pub asset: Asset,

    pub spot_base_atoms: i128,

    pub linear_base_atoms: i128,

    pub net_base_atoms: i128,

    pub spot_gross_cents: u128,

    pub linear_gross_cents: u128,

    pub gross_cents: u128,

    /// Net underlying delta at the spot mark,
    /// rounded away from zero.
    ///
    /// Not the sum of independently priced futures
    /// market notionals.
    pub net_spot_delta_cents: i128,
}

/// AssetBasisRisk base atoms use BASE_SCALE.
///
/// Existing LinearExposure rows retain their native
/// base_scale.
///
/// All money fields use USD cents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasisSummary {
    pub portfolio_id: String,

    pub universe_version: u64,

    pub snapshot_version: u64,

    pub assessed_at: u64,

    pub valid_until: u64,

    pub assets: BTreeMap<Asset, AssetBasisRisk>,

    pub linear: BTreeMap<
        LinearInstrumentId,
        LinearExposure,
    >,

    pub gross_cents: u128,

    /// Sum of absolute per-asset deltas.
    ///
    /// No BTC/ETH/SOL cross-netting.
    pub absolute_net_spot_delta_cents: u128,
}

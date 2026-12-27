use crate::basis::carry::{CarryLimits, CarryPlan, CollateralStress};
use crate::basis::{
    BasisChange, BasisLimits, BasisPhase, BasisSnapshot, BasisUniverse, MarginRate, StressScenario,
};
use crate::{Asset, LedgerScope, LinearInstrumentId};
use std::collections::BTreeMap;

/// Frozen, independently reconciled inputs for one review window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    pub scope: LedgerScope,
    /// Includes the collateral allocation exactly once.
    pub total_usd_atoms: u128,
    pub fee_bps: u32,
    pub collar_bps: u32,
    pub universe: BasisUniverse,
    pub snapshot: BasisSnapshot,
    pub scenarios: Vec<StressScenario>,
    pub rates: BTreeMap<LinearInstrumentId, MarginRate>,
    pub basis_limits: BasisLimits,
    pub plan: CarryPlan,
    pub limits: CarryLimits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub scope: LedgerScope,
    pub id: String,
    pub universe_version: u64,
    pub snapshot_version: u64,
    pub change: BasisChange,
    pub spot_limit_ticks: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Reserve,
    /// Any ambiguous leg blocks release and further packages.
    Freeze,
    /// Trusted reference establishing that neither leg was sent.
    ReleaseUnsent(String),
    /// Receipt only. Only the paired terminal transition can create this record.
    ReconcilePaper,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub sequence: u64,
    pub at: u64,
    pub package: Package,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub package: Package,
    pub purchase_atoms: u128,
    pub fee_atoms: u128,
    pub sell_lots: u64,
    pub extra_collateral_atoms: u128,
    pub phase: BasisPhase,
    pub stress: CollateralStress,
    pub frozen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub sequence: u64,
    pub at: u64,
    pub valid_until: u64,
    pub cash_free_atoms: u128,
    pub baseline_collateral_atoms: u128,
    pub collateral_free_atoms: u128,
    pub free_lots: BTreeMap<Asset, u64>,
    pub active: Option<Hold>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub event: Event,
    pub after: View,
}

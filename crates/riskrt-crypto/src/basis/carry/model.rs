use std::collections::BTreeMap;

use crate::basis::{BasisChange, BasisLimits, BasisPhase, MarginRate, PhaseReport, StressScenario};

use crate::{Asset, LinearInstrumentId};

pub const PPM: u128 = 1_000_000;

pub const YEAR_SECONDS: u64 = 365 * 86_400;

pub const MAX_HORIZON_SECONDS: u64 = 90 * 86_400;

pub const MAX_FUNDING_EVENTS: usize = 4096;

/// Funding forecasts for a perpetual.
///
/// Positive rates mean longs pay shorts.
///
/// Events occur at:
///
/// first_at + n * interval_seconds
///
/// Include every event in (start_at, end_at],
/// including zero-rate events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundingSchedule {
    pub observed_at: u64,

    pub first_at: u64,

    pub interval_seconds: u64,

    pub rates_ppm: Vec<i32>,
}

/// Annualized nonnegative spot financing charge.
///
/// Models financing or opportunity cost on the whole
/// marked spot inventory, not an actual loan balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinancingRate {
    pub observed_at: u64,

    pub annual_ppm: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarryPlan {
    pub start_at: u64,

    pub end_at: u64,

    pub funding: BTreeMap<LinearInstrumentId, FundingSchedule>,

    pub financing: BTreeMap<Asset, FinancingRate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FundingEstimate {
    pub events: usize,

    pub debit_cents: u128,

    pub credit_cents: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarryEstimate {
    pub valid_until: u64,

    pub end_at: u64,

    pub funding: BTreeMap<LinearInstrumentId, FundingEstimate>,

    pub financing: BTreeMap<Asset, u128>,

    pub funding_debit_cents: u128,

    pub funding_credit_cents: u128,

    pub financing_debit_cents: u128,

    pub gross_debit_cents: u128,

    /// Credits less debits.
    ///
    /// Forecast only, not settled P&L.
    pub net_carry_cents: i128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollateralCase {
    Unshocked,

    Scenario(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollateralStress {
    pub case: CollateralCase,

    pub gross_derivative_cents: u128,

    /// Sum of adverse variation losses without
    /// favorable offsets.
    pub variation_loss_cents: u128,

    pub funding_reserve_cents: u128,

    pub buffer_cents: u128,

    pub initial_margin_cents: u128,

    pub maintenance_margin_cents: u128,

    pub available_cents: u128,

    pub initial_required_cents: u128,

    pub maintenance_required_cents: u128,

    pub initial_shortfall_cents: u128,

    pub maintenance_shortfall_cents: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarryLimits {
    pub max_financing_debit_cents: u128,

    pub max_funding_reserve_cents: u128,

    pub max_gross_carry_debit_cents: u128,

    pub max_stressed_initial_required_cents: u128,

    pub collateral_buffer_cents: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryBreach {
    Financing,

    FundingReserve,

    GrossCarryDebit,

    StressedInitialLimit,

    InitialShortfall,

    MaintenanceShortfall,
}

pub struct CarryReviewSpec<'a> {
    pub change: &'a BasisChange,

    pub scenarios: &'a [StressScenario],

    pub rates: &'a BTreeMap<LinearInstrumentId, MarginRate>,

    pub basis_limits: &'a BasisLimits,

    pub plan: &'a CarryPlan,

    pub limits: &'a CarryLimits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarryPhase {
    pub phase: BasisPhase,

    pub basis: PhaseReport,

    pub carry: CarryEstimate,

    pub collateral: Vec<CollateralStress>,

    pub breaches: Vec<CarryBreach>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarryPackageReport {
    pub change: BasisChange,

    pub basis_limits: BasisLimits,

    pub limits: CarryLimits,

    pub plan: CarryPlan,

    pub scenarios: Vec<StressScenario>,

    pub rates: BTreeMap<LinearInstrumentId, MarginRate>,

    pub phases: [CarryPhase; 4],

    pub valid_until: u64,

    pub all_within_limits: bool,
}

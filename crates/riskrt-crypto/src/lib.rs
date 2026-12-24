//! Deterministic crypto risk infrastructure.
//!
//! Supports:
//! - Exact fixed-point USD spot exposure.
//! - Multi-asset portfolio risk summaries.
//! - Concentration and risk limit utilization.
//! - Shared policy and snapshot validation.
//! - Standalone spot pre-trade assessment.
//! - Cash and inventory reservations.
//! - Approval lifecycle management.
//! - Durable journaling and deterministic recovery.
//! - Exclusive journal writer ownership.
//! - Read-only journal inspection.
//! - USD-quoted linear futures specifications.
//! - Signed derivative exposure.
//! - Exact paper portfolio accounting.
//! - Partial-fill and fee application.
//! - Idempotent accounting evidence application.
//! - Paper accounting reservation adjustments.
//! - Mixed spot/futures gross and net exposure.
//! - Basis stress and hypothetical gross margin.
//! - Two-leg package endpoint analysis.
//!
//! Mixed spot/futures basis analytics are diagnostic.
//! They do not extend the existing spot approval authority
//! or authorize multi-leg execution.
//!
//! This crate does not communicate with execution venues
//! or authenticate external execution evidence.

#![forbid(unsafe_code)]

mod math;
mod model;
mod review;
mod validation;

pub mod approval;
pub mod basis;
pub mod codec;
pub mod concentration;
pub mod derivatives;
pub mod event;
pub mod exposure;
pub mod journal;
pub mod ledger;
pub mod portfolio;
pub mod registry;
pub mod replay;
pub mod reservation;

pub use model::*;

pub use review::assess_spot;

pub use exposure::{AssetExposure, marked_exposure};

pub use concentration::{
    LimitUtilization,
    concentration_bps,
    limit_utilization,
};

pub use portfolio::{
    PortfolioAssetRisk,
    PortfolioRiskSummary,
    summarize_portfolio,
};

pub use derivatives::{
    LinearContractKind,
    LinearContractSpec,
    LinearExposure,
    LinearInstrumentId,
    LinearMark,
    LinearPosition,
    LinearRiskError,
    marked_linear_exposure,
};

pub use ledger::{
    FillReceipt,
    LedgerAssetView,
    LedgerEnvironment,
    LedgerError,
    LedgerFill,
    LedgerHold,
    LedgerOrder,
    LedgerScope,
    LedgerTerminalEvidence,
    LedgerView,
    OrderProgress,
    ReserveReceipt,
    SpotLedger,
    TerminalReceipt,
    USD_ATOMS_PER_CENT,
    USD_ATOMS_PER_DOLLAR,
    USD_SCALE,
    exact_quote_atoms,
};

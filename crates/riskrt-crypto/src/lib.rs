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
//!
//! This crate does not communicate with execution venues.
//! External snapshots and terminal evidence must be
//! independently established by trusted callers.
//!
//! A portfolio summary or successful assessment is not
//! authenticated live execution authority.

#![forbid(unsafe_code)]

mod math;
mod model;
mod review;
mod validation;

pub mod approval;
pub mod codec;
pub mod concentration;
pub mod event;
pub mod exposure;
pub mod journal;
pub mod portfolio;
pub mod registry;
pub mod replay;
pub mod reservation;

pub use model::*;

pub use review::assess_spot;

pub use exposure::{AssetExposure, marked_exposure};

pub use concentration::{LimitUtilization, concentration_bps, limit_utilization};

pub use portfolio::{PortfolioAssetRisk, PortfolioRiskSummary, summarize_portfolio};

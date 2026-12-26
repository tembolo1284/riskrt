//! Diagnostic spot/linear-futures basis risk.
//!
//! No admission authority, collateral ledger,
//! venue margin engine or execution.

mod aggregate;
mod arithmetic;
#[cfg(unix)]
pub(crate) use arithmetic::total_base;
#[cfg(unix)]
pub(crate) fn unmatched_cents(base: i128, ticks: u64, units: crate::Units) -> Option<u128> {
    arithmetic::delta_cents(base, ticks, units)
        .ok()
        .map(i128::unsigned_abs)
}
mod margin;
mod model;
mod package;
mod stress;
mod validate;

pub mod carry;

pub use aggregate::summarize_basis;

pub use margin::{MarginEstimate, MarginRate, estimate_margin};

pub use model::*;

pub use package::{
    BasisChange, BasisLimits, BasisPhase, BasisReport, Breach, PhaseReport, evaluate_package,
};

pub use stress::{StressResult, StressScenario, stress_basis};

use crate::{LinearRiskError, Reject};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BasisError {
    InvalidUniverse,
    WrongPortfolio,
    InvalidSnapshot,
    Incomplete,
    InvalidScenario,
    InvalidMargin,
    InvalidPackage,
    InsufficientSpot,
    Overflow,
    Risk(Reject),
    Linear(LinearRiskError),
}

impl fmt::Display for BasisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "basis risk: {self:?}")
    }
}

impl std::error::Error for BasisError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Risk(error) => Some(error),
            Self::Linear(error) => Some(error),
            _ => None,
        }
    }
}

impl From<Reject> for BasisError {
    fn from(error: Reject) -> Self {
        Self::Risk(error)
    }
}

impl From<LinearRiskError> for BasisError {
    fn from(error: LinearRiskError) -> Self {
        Self::Linear(error)
    }
}

pub type BasisResult<T> = Result<T, BasisError>;

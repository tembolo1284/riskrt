//! Diagnostic spot/linear-futures basis risk.
//!
//! This is not an admission authority, collateral ledger,
//! margin engine or permission to transmit orders.

mod aggregate;
mod arithmetic;
mod margin;
mod model;
mod package;
mod stress;
mod validate;

pub use aggregate::summarize_basis;

pub use margin::{
    MarginEstimate,
    MarginRate,
    estimate_margin,
};

pub use model::*;

pub use package::{
    BasisChange,
    BasisLimits,
    BasisPhase,
    BasisReport,
    Breach,
    PhaseReport,
    evaluate_package,
};

pub use stress::{
    StressResult,
    StressScenario,
    stress_basis,
};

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
    fn from(value: Reject) -> Self {
        Self::Risk(value)
    }
}

impl From<LinearRiskError> for BasisError {
    fn from(value: LinearRiskError) -> Self {
        Self::Linear(value)
    }
}

pub type BasisResult<T> = Result<T, BasisError>;

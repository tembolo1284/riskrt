//! Diagnostic funding, financing and stressed collateral.
//!
//! No realized accruals, venue margin or approval issuance.

pub(crate) mod baseline;
mod collateral;
mod financing;
mod funding;
mod math;
mod model;
mod review;

pub use model::*;

pub use review::{estimate_carry, review_carry_package};

use super::BasisError;

use crate::Reject;

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryError {
    InvalidHorizon,
    InvalidFunding,
    InvalidFinancing,
    DatedExpiry,
    Overflow,
    Basis(BasisError),
    Risk(Reject),
}

impl fmt::Display for CarryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "carry risk: {self:?}")
    }
}

impl std::error::Error for CarryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Basis(error) => Some(error),
            Self::Risk(error) => Some(error),
            _ => None,
        }
    }
}

impl From<BasisError> for CarryError {
    fn from(error: BasisError) -> Self {
        Self::Basis(error)
    }
}

impl From<Reject> for CarryError {
    fn from(error: Reject) -> Self {
        Self::Risk(error)
    }
}

pub type CarryResult<T> = Result<T, CarryError>;

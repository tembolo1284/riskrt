//! Deterministic USD-quoted linear crypto derivatives risk.
//!
//! Initial supported instruments:
//! - Linear dated futures.
//! - Linear perpetual futures.
//!
//! Supported underlying assets are BTC, ETH and SOL.
//!
//! Contracts represent an exact quantity of the underlying
//! base asset. Prices are quoted in USD per base unit.
//!
//! Inverse contracts, quanto contracts, options, margin,
//! collateral and settlement are not implemented here.
//!
//! These calculations are diagnostic. They do not authorize
//! execution or establish venue-specific margin requirements.

mod exposure;

use std::fmt;

use crate::{Asset, Reject, Units};

pub use exposure::{LinearExposure, marked_linear_exposure};

/// Venue-qualified derivative instrument identity.
///
/// The combination of venue and product ID distinguishes
/// contracts with the same underlying asset.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinearInstrumentId {
    pub venue: String,

    pub product_id: String,
}

impl LinearInstrumentId {
    pub fn new(venue: impl Into<String>, product_id: impl Into<String>) -> Self {
        Self {
            venue: venue.into(),

            product_id: product_id.into(),
        }
    }

    pub fn is_valid(&self) -> bool {
        valid_identifier(&self.venue) && valid_identifier(&self.product_id)
    }
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Lifecycle classification of a linear futures contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearContractKind {
    Dated {
        /// Exclusive expiry timestamp in Unix seconds.
        expires_at: u64,
    },

    Perpetual,
}

impl LinearContractKind {
    pub const fn expires_at(&self) -> Option<u64> {
        match self {
            Self::Dated { expires_at } => Some(*expires_at),

            Self::Perpetual => None,
        }
    }
}

/// Exact specification of a USD-quoted linear contract.
///
/// The existing Units structure is interpreted as:
///
/// - quantity_atoms / 10^quantity_scale:
///   underlying base units per contract.
///
/// - price_atoms / 10^price_scale:
///   USD per base unit per price tick.
///
/// The caller must independently establish that the
/// instrument is genuinely linear and USD-quoted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearContractSpec {
    pub instrument_id: LinearInstrumentId,

    pub asset: Asset,

    pub kind: LinearContractKind,

    pub units: Units,
}

impl LinearContractSpec {
    pub fn validate(&self) -> Result<(), LinearRiskError> {
        if !self.instrument_id.is_valid() || !self.units.valid() {
            return Err(LinearRiskError::InvalidContract);
        }

        if self.kind.expires_at() == Some(0) {
            return Err(LinearRiskError::InvalidContract);
        }

        Ok(())
    }
}

/// Signed derivative position.
///
/// Positive contracts represent long exposure.
/// Negative contracts represent short exposure.
/// Zero represents a flat position.
///
/// Instrument units are supplied independently alongside
/// the position and must match the contract specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearPosition {
    pub instrument_id: LinearInstrumentId,

    pub units: Units,

    pub contracts: i64,
}

impl LinearPosition {
    pub const fn is_long(&self) -> bool {
        self.contracts > 0
    }

    pub const fn is_short(&self) -> bool {
        self.contracts < 0
    }

    pub const fn is_flat(&self) -> bool {
        self.contracts == 0
    }

    pub const fn absolute_contracts(&self) -> u64 {
        self.contracts.unsigned_abs()
    }
}

/// Independently observed derivative reference mark.
///
/// Units must agree exactly with the contract and position
/// metadata. This prevents accidental valuation using the
/// wrong price increment or contract multiplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearMark {
    pub instrument_id: LinearInstrumentId,

    pub units: Units,

    pub mark_ticks: u64,

    pub observed_at: u64,
}

/// Derivative-specific risk calculation failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearRiskError {
    InvalidContract,

    InstrumentMismatch,

    UnitsMismatch,

    InvalidMark,

    InvalidEvidenceAge,

    ContractExpired,

    /// Shared evidence or checked arithmetic error.
    Risk(Reject),
}

impl fmt::Display for LinearRiskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Risk(error) => {
                write!(f, "linear derivatives risk error: {error}")
            }

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for LinearRiskError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Risk(error) => Some(error),

            _ => None,
        }
    }
}

impl From<Reject> for LinearRiskError {
    fn from(value: Reject) -> Self {
        Self::Risk(value)
    }
}

//! Exact exposure calculations for linear crypto derivatives.
//!
//! Gross USD exposure is rounded upward to cents.
//! Signed USD exposure preserves the direction of the position
//! and uses the same rounded magnitude.
//!
//! Signed base exposure is retained exactly in atomic units.
//!
//! Independently rounded USD notionals must not be treated as
//! exact net hedge exposure. Future multi-leg risk aggregation
//! should normalize and net exact base quantities before
//! monetary rounding where appropriate.

use crate::math::notional;

use crate::validation::evidence_expiry;

use crate::{Asset, Reject};

use super::{
    LinearContractKind, LinearContractSpec, LinearInstrumentId, LinearMark, LinearPosition,
    LinearRiskError,
};

/// Marked risk exposure of one linear futures position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearExposure {
    pub instrument_id: LinearInstrumentId,

    pub asset: Asset,

    pub kind: LinearContractKind,

    /// Signed position quantity in whole contracts.
    pub contracts: i64,

    /// Signed underlying base exposure in exact atomic units.
    ///
    /// Actual base exposure:
    /// signed_base_atoms / 10^base_scale.
    pub signed_base_atoms: i128,

    pub base_scale: u32,

    /// USD reference price expressed in instrument ticks.
    pub mark_ticks: u64,

    pub mark_observed_at: u64,

    /// Absolute marked notional, rounded upward to USD cents.
    ///
    /// This is exposure, not margin or contract market value.
    pub gross_notional_cents: u128,

    /// Directional marked exposure in USD cents.
    ///
    /// Long positions are positive.
    /// Short positions are negative.
    ///
    /// The absolute magnitude is rounded upward.
    pub signed_notional_cents: i128,

    pub assessed_at: u64,

    /// Exclusive validity deadline.
    ///
    /// For dated futures, this cannot extend beyond
    /// the contract expiry.
    pub valid_until: u64,
}

impl LinearExposure {
    pub const fn is_long(&self) -> bool {
        self.contracts > 0
    }

    pub const fn is_short(&self) -> bool {
        self.contracts < 0
    }

    pub const fn is_flat(&self) -> bool {
        self.contracts == 0
    }

    pub const fn is_expired(&self, now: u64) -> bool {
        now >= self.valid_until
    }
}

/// Calculate exact base exposure and conservative marked
/// USD exposure for a signed linear futures position.
///
/// The caller supplies the reference timestamp and the
/// maximum permitted market-data age.
///
/// Expired contracts are rejected because settlement and
/// delivery handling have not yet been implemented.
///
/// No margin, collateral or execution authorization is
/// calculated by this function.
pub fn marked_linear_exposure(
    spec: &LinearContractSpec,
    position: &LinearPosition,
    mark: &LinearMark,
    now: u64,
    max_age_seconds: u64,
) -> Result<LinearExposure, LinearRiskError> {
    // --------------------------------------------------------
    // 1. Validate the contract specification.
    // --------------------------------------------------------

    spec.validate()?;

    if max_age_seconds == 0 {
        return Err(LinearRiskError::InvalidEvidenceAge);
    }

    // --------------------------------------------------------
    // 2. Establish exact instrument identity and units.
    // --------------------------------------------------------

    if position.instrument_id != spec.instrument_id || mark.instrument_id != spec.instrument_id {
        return Err(LinearRiskError::InstrumentMismatch);
    }

    if position.units != spec.units || mark.units != spec.units {
        return Err(LinearRiskError::UnitsMismatch);
    }

    // --------------------------------------------------------
    // 3. Validate contract lifecycle and reference mark.
    // --------------------------------------------------------

    if let Some(expires_at) = spec.kind.expires_at()
        && now >= expires_at
    {
        return Err(LinearRiskError::ContractExpired);
    }

    if mark.mark_ticks == 0 {
        return Err(LinearRiskError::InvalidMark);
    }

    let mut valid_until = evidence_expiry(mark.observed_at, now, max_age_seconds)?;

    if let Some(expires_at) = spec.kind.expires_at() {
        valid_until = valid_until.min(expires_at);
    }

    // --------------------------------------------------------
    // 4. Calculate exact signed base-asset exposure.
    // --------------------------------------------------------

    let signed_base_atoms = i128::from(position.contracts)
        .checked_mul(i128::from(spec.units.quantity_atoms))
        .ok_or(Reject::ArithmeticOverflow)?;

    // --------------------------------------------------------
    // 5. Calculate conservative absolute USD notional.
    // --------------------------------------------------------

    let gross_notional_cents =
        notional(position.absolute_contracts(), mark.mark_ticks, spec.units)?;

    // Use a symmetric signed representation.
    // Reject rather than truncate an unrepresentable magnitude.

    let signed_magnitude =
        i128::try_from(gross_notional_cents).map_err(|_| Reject::ArithmeticOverflow)?;

    let signed_notional_cents = if position.is_short() {
        -signed_magnitude
    } else {
        signed_magnitude
    };

    // --------------------------------------------------------
    // 6. Return deterministic exposure evidence.
    // --------------------------------------------------------

    Ok(LinearExposure {
        instrument_id: spec.instrument_id.clone(),

        asset: spec.asset,

        kind: spec.kind,

        contracts: position.contracts,

        signed_base_atoms,

        base_scale: spec.units.quantity_scale,

        mark_ticks: mark.mark_ticks,

        mark_observed_at: mark.observed_at,

        gross_notional_cents,

        signed_notional_cents,

        assessed_at: now,

        valid_until,
    })
}

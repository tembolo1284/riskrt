//! Checked execution deadline calculations.

use std::time::{SystemTime, UNIX_EPOCH};

use pauli_planck::paper_plan::MAX_PLAN_LIFETIME_MS;

use super::{GateError, GateResult};

/// Conservative allowance for time spent constructing
/// the Pauli execution plan.
///
/// The actual resulting deadline is checked independently.
const PREPARATION_MARGIN_MS: u64 = 100;

pub fn unix_millis() -> GateResult<u64> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| GateError::ClockFailure)?;

    u64::try_from(duration.as_millis()).map_err(|_| GateError::ClockFailure)
}

pub(super) fn deadline_ms(expires_at_seconds: u64) -> GateResult<u64> {
    expires_at_seconds
        .checked_mul(1_000)
        .ok_or(GateError::ClockFailure)
}

pub(super) fn bounded_lifetime(
    now_ms: u64,
    risk_deadline_ms: u64,
    requested_ms: u64,
) -> GateResult<u64> {
    if requested_ms == 0 || requested_ms > MAX_PLAN_LIFETIME_MS {
        return Err(GateError::InvalidLifetime);
    }

    let remaining = risk_deadline_ms
        .checked_sub(now_ms)
        .ok_or(GateError::Expired)?;

    let usable = remaining
        .checked_sub(PREPARATION_MARGIN_MS)
        .filter(|value| *value > 0)
        .ok_or(GateError::Expired)?;

    Ok(requested_ms.min(usable))
}

pub(super) fn verify_deadlines(
    now_ms: u64,
    plan_deadline_ms: u64,
    risk_deadline_ms: u64,
) -> GateResult<()> {
    if plan_deadline_ms > risk_deadline_ms {
        return Err(GateError::DeadlineMismatch);
    }

    if now_ms >= plan_deadline_ms || now_ms >= risk_deadline_ms {
        return Err(GateError::Expired);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risk_expiry_is_converted_exactly() {
        assert_eq!(deadline_ms(1_005).unwrap(), 1_005_000);
    }

    #[test]
    fn conversion_rejects_overflow() {
        assert!(deadline_ms(u64::MAX).is_err());
    }

    #[test]
    fn requested_lifetime_is_preserved_when_safe() {
        assert_eq!(bounded_lifetime(1_000, 20_000, 5_000).unwrap(), 5_000);
    }

    #[test]
    fn short_risk_lifetime_caps_execution_plan() {
        assert_eq!(bounded_lifetime(1_000, 2_000, 5_000).unwrap(), 900);
    }

    #[test]
    fn rejects_zero_lifetime() {
        assert!(matches!(
            bounded_lifetime(1_000, 2_000, 0),
            Err(GateError::InvalidLifetime)
        ));
    }

    #[test]
    fn rejects_excessive_lifetime() {
        assert!(matches!(
            bounded_lifetime(1_000, 100_000, 30_001),
            Err(GateError::InvalidLifetime)
        ));
    }

    #[test]
    fn rejects_insufficient_preparation_time() {
        assert!(matches!(
            bounded_lifetime(1_000, 1_100, 1_000),
            Err(GateError::Expired)
        ));
    }

    #[test]
    fn deadline_is_exclusive() {
        assert!(verify_deadlines(999, 1_000, 1_000).is_ok());

        assert!(matches!(
            verify_deadlines(1_000, 1_000, 1_000),
            Err(GateError::Expired)
        ));
    }

    #[test]
    fn plan_cannot_outlive_risk_approval() {
        assert!(matches!(
            verify_deadlines(500, 1_001, 1_000),
            Err(GateError::DeadlineMismatch)
        ));
    }
}

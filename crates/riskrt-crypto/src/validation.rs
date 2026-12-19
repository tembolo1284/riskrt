//! Shared validation for crypto spot risk evidence.
//!
//! Portfolio analytics and pre-trade review use the same
//! structural policy and snapshot validation rules.
//!
//! The trading kill switch is deliberately separate:
//! analytics may inspect a disabled policy, while pre-trade
//! review must reject new orders.

use crate::{Policy, Reject, Snapshot};

/// Calculate the exclusive validity deadline for evidence.
///
/// Evidence with an age exactly equal to max_age remains
/// valid. Future evidence and arithmetic overflow reject.
fn evidence_expiry(observed: u64, now: u64, max_age: u64) -> Result<u64, Reject> {
    let age = now.checked_sub(observed).ok_or(Reject::FutureEvidence)?;

    if age > max_age {
        return Err(Reject::StaleEvidence);
    }

    observed
        .checked_add(max_age)
        .and_then(|value| value.checked_add(1))
        .ok_or(Reject::ArithmeticOverflow)
}

/// Validate the configured policy independently of its
/// trading-enabled state.
///
/// A disabled but structurally valid policy may still be
/// used for diagnostic portfolio analytics.
pub(crate) fn validate_policy_structure(policy: &Policy) -> Result<(), Reject> {
    if policy.version == 0
        || policy.portfolio_id.trim().is_empty()
        || policy.max_age_seconds == 0
        || policy.max_price_deviation_bps > 10_000
        || policy.fee_buffer_bps > 10_000
        || policy.max_gross_position_cents == 0
        || policy.products.is_empty()
        || policy.products.values().any(|limits| {
            !limits.units.valid()
                || limits.max_order_lots == 0
                || limits.max_order_cents == 0
                || limits.max_position_cents == 0
        })
    {
        return Err(Reject::InvalidPolicy);
    }

    Ok(())
}

/// Validate a policy for new order admission.
///
/// Preserve kill-switch rejection precedence.
pub(crate) fn validate_enabled_policy(policy: &Policy) -> Result<(), Reject> {
    if !policy.enabled {
        return Err(Reject::Disabled);
    }

    validate_policy_structure(policy)
}

/// Validate portfolio-level snapshot evidence.
///
/// The policy must already have passed structural validation.
///
/// Position and mark validation is performed separately so
/// pre-trade review can preserve its existing requested-product
/// rejection precedence.
pub(crate) fn validate_snapshot_header(
    policy: &Policy,
    snapshot: &Snapshot,
    now: u64,
) -> Result<u64, Reject> {
    if snapshot.portfolio_id != policy.portfolio_id {
        return Err(Reject::WrongPortfolio);
    }

    if !snapshot.complete_and_idle {
        return Err(Reject::UnreconciledOrBusy);
    }

    if snapshot.version == 0 || snapshot.assets.len() != policy.products.len() {
        return Err(Reject::InvalidSnapshot);
    }

    evidence_expiry(snapshot.observed_at, now, policy.max_age_seconds)
}

/// Validate every configured asset's inventory, units
/// and market reference price.
///
/// Every enabled product must have a corresponding snapshot
/// row, even when the position is zero.
///
/// Returns the earliest exclusive evidence expiry across
/// the portfolio snapshot and all individual asset marks.
pub(crate) fn validate_snapshot_positions(
    policy: &Policy,
    snapshot: &Snapshot,
    now: u64,
    snapshot_valid_until: u64,
) -> Result<u64, Reject> {
    let mut valid_until = snapshot_valid_until;

    for (asset, product) in &policy.products {
        let state = snapshot.assets.get(asset).ok_or(Reject::InvalidSnapshot)?;

        if state.units != product.units {
            return Err(Reject::UnitsMismatch);
        }

        if state.mark_ticks == 0 {
            return Err(Reject::InvalidSnapshot);
        }

        if state.available_lots > state.position_lots {
            return Err(Reject::InvalidSnapshot);
        }

        let mark_expiry = evidence_expiry(state.mark_observed_at, now, policy.max_age_seconds)?;

        valid_until = valid_until.min(mark_expiry);
    }

    Ok(valid_until)
}

/// Validate a complete reconciled spot portfolio snapshot.
///
/// The caller must first validate the policy structure.
///
/// This is the standard evidence-validation path for
/// portfolio-wide diagnostic analytics.
pub(crate) fn validate_snapshot(
    policy: &Policy,
    snapshot: &Snapshot,
    now: u64,
) -> Result<u64, Reject> {
    let snapshot_valid_until = validate_snapshot_header(policy, snapshot, now)?;

    validate_snapshot_positions(policy, snapshot, now, snapshot_valid_until)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_expiry_is_exclusive() {
        assert_eq!(evidence_expiry(995, 1_000, 5), Ok(1_001));

        assert_eq!(evidence_expiry(995, 1_001, 5), Err(Reject::StaleEvidence));
    }

    #[test]
    fn future_evidence_is_rejected() {
        assert_eq!(
            evidence_expiry(1_001, 1_000, 5),
            Err(Reject::FutureEvidence)
        );
    }

    #[test]
    fn expiry_arithmetic_overflow_is_rejected() {
        assert_eq!(
            evidence_expiry(u64::MAX, u64::MAX, 1,),
            Err(Reject::ArithmeticOverflow)
        );

        assert_eq!(
            evidence_expiry(u64::MAX - 1, u64::MAX, 1,),
            Err(Reject::ArithmeticOverflow)
        );
    }
}

//! Consolidated multi-asset spot portfolio risk analytics.
//!
//! Portfolio summaries report current marked exposure,
//! concentration and existing risk limit utilization.
//!
//! A breached limit is reported as diagnostic information,
//! rather than hiding the portfolio behind an order rejection.
//!
//! These summaries do not reserve resources or authorize
//! execution.

use std::collections::BTreeMap;

use crate::concentration::{LimitUtilization, concentration_bps, limit_utilization};

use crate::exposure::{AssetExposure, marked_exposure};

use crate::{Asset, Policy, Reject, Snapshot};

/// Risk analytics for one asset within a portfolio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortfolioAssetRisk {
    pub exposure: AssetExposure,

    /// Utilization of the configured position exposure limit.
    pub position_limit: LimitUtilization,

    /// Percentage of the total marked crypto exposure,
    /// represented in basis points and rounded upward.
    pub concentration_bps: u128,
}

/// Deterministic diagnostic summary of a complete,
/// reconciled spot portfolio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortfolioRiskSummary {
    pub portfolio_id: String,

    pub policy_version: u64,

    pub snapshot_version: u64,

    /// The policy kill switch is reported independently
    /// from the portfolio's measured exposure.
    pub policy_enabled: bool,

    pub snapshot_observed_at: u64,

    pub assessed_at: u64,

    /// Exclusive expiry for the underlying evidence.
    pub valid_until: u64,

    /// Available USD reported by the reconciled snapshot.
    ///
    /// This is not total portfolio equity.
    pub available_usd_cents: u128,

    /// Utilization of the portfolio gross exposure limit.
    pub gross_limit: LimitUtilization,

    /// Deterministically ordered per-asset analytics.
    pub assets: BTreeMap<Asset, PortfolioAssetRisk>,
}

impl PortfolioRiskSummary {
    /// Sum of conservatively rounded marked spot exposures.
    ///
    /// USD cash is excluded from gross crypto exposure.
    pub const fn gross_marked_cents(&self) -> u128 {
        self.gross_limit.used_cents
    }

    pub fn has_limit_breach(&self) -> bool {
        self.gross_limit.is_breached()
            || self
                .assets
                .values()
                .any(|risk| risk.position_limit.is_breached())
    }

    pub fn asset(&self, asset: Asset) -> Option<&PortfolioAssetRisk> {
        self.assets.get(&asset)
    }

    pub const fn is_expired(&self, now: u64) -> bool {
        now >= self.valid_until
    }
}

/// Validate structural policy requirements.
///
/// Unlike pre-trade review, analytics may report a portfolio
/// even when the policy kill switch is disabled.
///
/// The disabled state remains explicitly visible in the
/// returned summary.
fn validate_policy_structure(policy: &Policy) -> Result<(), Reject> {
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

/// Calculate an exclusive validity deadline.
///
/// The age convention matches standalone spot review:
/// evidence of exactly max_age seconds is still valid.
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

/// Produce an independently calculated diagnostic risk summary.
///
/// The caller supplies an already reconciled spot-only portfolio
/// snapshot and the corresponding risk policy.
///
/// Existing exposure breaches are returned in the summary.
///
/// Incomplete, inconsistent, future-dated or stale evidence
/// causes a rejection.
///
/// This function does not determine whether a subsequent order
/// is admissible. All orders must still undergo pre-trade review.
pub fn summarize_portfolio(
    policy: &Policy,
    snapshot: &Snapshot,
    now: u64,
) -> Result<PortfolioRiskSummary, Reject> {
    // --------------------------------------------------------
    // 1. Validate policy and portfolio scope.
    // --------------------------------------------------------

    validate_policy_structure(policy)?;

    if snapshot.portfolio_id != policy.portfolio_id {
        return Err(Reject::WrongPortfolio);
    }

    if !snapshot.complete_and_idle {
        return Err(Reject::UnreconciledOrBusy);
    }

    if snapshot.version == 0 || snapshot.assets.len() != policy.products.len() {
        return Err(Reject::InvalidSnapshot);
    }

    let mut valid_until = evidence_expiry(snapshot.observed_at, now, policy.max_age_seconds)?;

    // --------------------------------------------------------
    // 2. Validate every product and calculate marked exposures.
    // --------------------------------------------------------

    let mut exposures = BTreeMap::new();

    let mut gross_marked_cents = 0_u128;

    for (&asset, limits) in &policy.products {
        let state = snapshot.assets.get(&asset).ok_or(Reject::InvalidSnapshot)?;

        if state.units != limits.units {
            return Err(Reject::UnitsMismatch);
        }

        let exposure = marked_exposure(asset, state)?;

        let mark_expiry = evidence_expiry(state.mark_observed_at, now, policy.max_age_seconds)?;

        valid_until = valid_until.min(mark_expiry);

        gross_marked_cents = gross_marked_cents
            .checked_add(exposure.marked_position_cents)
            .ok_or(Reject::ArithmeticOverflow)?;

        exposures.insert(asset, exposure);
    }

    // --------------------------------------------------------
    // 3. Calculate aggregate portfolio limit utilization.
    // --------------------------------------------------------

    let gross_limit = limit_utilization(gross_marked_cents, policy.max_gross_position_cents)?;

    // --------------------------------------------------------
    // 4. Calculate per-asset limits and concentration.
    // --------------------------------------------------------

    let mut assets = BTreeMap::new();

    for (asset, exposure) in exposures {
        let limits = policy.products.get(&asset).ok_or(Reject::InvalidPolicy)?;

        let position_limit =
            limit_utilization(exposure.marked_position_cents, limits.max_position_cents)?;

        let concentration = concentration_bps(exposure.marked_position_cents, gross_marked_cents)?;

        assets.insert(
            asset,
            PortfolioAssetRisk {
                exposure,

                position_limit,

                concentration_bps: concentration,
            },
        );
    }

    // --------------------------------------------------------
    // 5. Publish the diagnostic summary.
    // --------------------------------------------------------

    Ok(PortfolioRiskSummary {
        portfolio_id: snapshot.portfolio_id.clone(),

        policy_version: policy.version,

        snapshot_version: snapshot.version,

        policy_enabled: policy.enabled,

        snapshot_observed_at: snapshot.observed_at,

        assessed_at: now,

        valid_until,

        available_usd_cents: snapshot.available_usd_cents,

        gross_limit,

        assets,
    })
}

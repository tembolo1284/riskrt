use crate::math::{buffered, inside_collar, notional};
use crate::{Assessment, Policy, Reject, Side, Snapshot, SpotOrder};

/// Calculate the exclusive validity deadline for observed evidence.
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

/// Validate the risk policy before assessing any order.
///
/// The policy must be explicitly configured. Invalid or disabled
/// policies fail closed.
fn validate_policy(policy: &Policy) -> Result<(), Reject> {
    if !policy.enabled {
        return Err(Reject::Disabled);
    }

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

/// Deterministically assess a standalone spot limit order.
///
/// Risk is assessed using a hypothetical complete fill.
///
/// For the requested asset, the greater of the independent reference
/// mark and the proposed limit price is used for conservative exposure
/// and order notional calculations.
///
/// This function does not:
///
/// - Submit an order.
/// - Reserve balances.
/// - Authenticate external snapshots.
/// - Coordinate multiple orders or legs.
/// - Issue authenticated execution authority.
///
/// The caller must establish a complete and reconciled portfolio
/// with no outstanding execution uncertainty.
pub fn assess_spot(
    policy: &Policy,
    snapshot: &Snapshot,
    order: &SpotOrder,
    now: u64,
) -> Result<Assessment, Reject> {
    // ------------------------------------------------------------
    // 1. Validate the policy and portfolio identity.
    // ------------------------------------------------------------

    validate_policy(policy)?;

    if order.portfolio_id != policy.portfolio_id || snapshot.portfolio_id != policy.portfolio_id {
        return Err(Reject::WrongPortfolio);
    }

    // ------------------------------------------------------------
    // 2. Require a complete, reconciled and idle portfolio.
    // ------------------------------------------------------------

    if !snapshot.complete_and_idle {
        return Err(Reject::UnreconciledOrBusy);
    }

    if snapshot.version == 0 || snapshot.assets.len() != policy.products.len() {
        return Err(Reject::InvalidSnapshot);
    }

    let mut valid_until = evidence_expiry(snapshot.observed_at, now, policy.max_age_seconds)?;

    // ------------------------------------------------------------
    // 3. Resolve the requested instrument and its risk policy.
    // ------------------------------------------------------------

    let limits = policy
        .products
        .get(&order.asset)
        .ok_or(Reject::UnsupportedProduct)?;

    let target = snapshot
        .assets
        .get(&order.asset)
        .ok_or(Reject::InvalidSnapshot)?;

    // ------------------------------------------------------------
    // 4. Validate all portfolio positions and independent marks.
    // ------------------------------------------------------------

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

    // ------------------------------------------------------------
    // 5. Validate the proposed order.
    // ------------------------------------------------------------

    if order.units != limits.units {
        return Err(Reject::UnitsMismatch);
    }

    if order.lots == 0 || order.limit_ticks == 0 {
        return Err(Reject::InvalidOrder);
    }

    if order.lots > limits.max_order_lots {
        return Err(Reject::QuantityLimit);
    }

    if !inside_collar(
        order.limit_ticks,
        target.mark_ticks,
        policy.max_price_deviation_bps,
    ) {
        return Err(Reject::PriceCollar);
    }

    // ------------------------------------------------------------
    // 6. Calculate actual and conservative order notionals.
    // ------------------------------------------------------------

    let risk_ticks = target.mark_ticks.max(order.limit_ticks);

    let limit_notional_cents = notional(order.lots, order.limit_ticks, order.units)?;

    let conservative_order_cents = notional(order.lots, risk_ticks, order.units)?;

    if conservative_order_cents > limits.max_order_cents {
        return Err(Reject::OrderNotionalLimit);
    }

    // ------------------------------------------------------------
    // 7. Assess cash requirements or available inventory.
    // ------------------------------------------------------------

    let (projected_position_lots, required_usd_cents) = match order.side {
        Side::Buy => {
            let required = buffered(limit_notional_cents, policy.fee_buffer_bps)?;

            if required > snapshot.available_usd_cents {
                return Err(Reject::InsufficientUsd);
            }

            let position = target
                .position_lots
                .checked_add(order.lots)
                .ok_or(Reject::ArithmeticOverflow)?;

            (position, required)
        }

        Side::Sell => {
            if order.lots > target.available_lots {
                return Err(Reject::InsufficientInventory);
            }

            let position = target.position_lots - order.lots;

            (position, 0)
        }
    };

    // ------------------------------------------------------------
    // 8. Calculate projected asset and portfolio exposures.
    // ------------------------------------------------------------

    let mut projected_gross_cents = 0_u128;
    let mut projected_position_cents = 0_u128;

    for (asset, product) in &policy.products {
        let state = snapshot.assets.get(asset).ok_or(Reject::InvalidSnapshot)?;

        let (lots, ticks) = if *asset == order.asset {
            (projected_position_lots, risk_ticks)
        } else {
            (state.position_lots, state.mark_ticks)
        };

        let exposure = notional(lots, ticks, product.units)?;

        if exposure > product.max_position_cents {
            return Err(Reject::PositionLimit(*asset));
        }

        projected_gross_cents = projected_gross_cents
            .checked_add(exposure)
            .ok_or(Reject::ArithmeticOverflow)?;

        if *asset == order.asset {
            projected_position_cents = exposure;
        }
    }

    // ------------------------------------------------------------
    // 9. Enforce the aggregate portfolio exposure limit.
    // ------------------------------------------------------------

    if projected_gross_cents > policy.max_gross_position_cents {
        return Err(Reject::GrossPositionLimit);
    }

    // ------------------------------------------------------------
    // 10. Return deterministic assessment evidence.
    // ------------------------------------------------------------

    Ok(Assessment {
        policy_version: policy.version,
        snapshot_version: snapshot.version,
        assessed_at: now,
        valid_until,
        limit_notional_cents,
        conservative_order_cents,
        required_usd_cents,
        projected_position_lots,
        projected_position_cents,
        projected_gross_cents,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Asset, AssetState, ProductLimits, Units};
    use std::collections::BTreeMap;

    const NOW: u64 = 1_000;

    const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

    const UNITS: Units = Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    };

    fn fixture() -> (Policy, Snapshot, SpotOrder) {
        let product = ProductLimits {
            units: UNITS,
            max_order_lots: 10_000,
            max_order_cents: 900,
            max_position_cents: 1_000,
        };

        let policy = Policy {
            enabled: true,
            version: 7,
            portfolio_id: PORTFOLIO.to_owned(),
            max_age_seconds: 5,
            max_price_deviation_bps: 100,
            fee_buffer_bps: 100,
            max_gross_position_cents: 1_150,

            products: BTreeMap::from([(Asset::Btc, product), (Asset::Eth, product)]),
        };

        let snapshot = Snapshot {
            version: 42,
            portfolio_id: PORTFOLIO.to_owned(),
            observed_at: NOW,
            complete_and_idle: true,
            available_usd_cents: 909,

            assets: BTreeMap::from([
                (
                    Asset::Btc,
                    AssetState {
                        units: UNITS,
                        position_lots: 0,
                        available_lots: 0,
                        mark_ticks: 9_000_000,
                        mark_observed_at: NOW - 1,
                    },
                ),
                (
                    Asset::Eth,
                    AssetState {
                        units: UNITS,
                        position_lots: 100_000,
                        available_lots: 100_000,
                        mark_ticks: 250_000,
                        mark_observed_at: NOW,
                    },
                ),
            ]),
        };

        let order = SpotOrder {
            portfolio_id: PORTFOLIO.to_owned(),
            asset: Asset::Btc,
            side: Side::Buy,
            units: UNITS,
            lots: 10_000,
            limit_ticks: 9_000_000,
        };

        (policy, snapshot, order)
    }

    #[test]
    fn nine_dollar_buy_passes_at_exact_caps() {
        let (p, s, o) = fixture();

        let result = assess_spot(&p, &s, &o, NOW).unwrap();

        assert_eq!(result.policy_version, 7);
        assert_eq!(result.snapshot_version, 42);
        assert_eq!(result.limit_notional_cents, 900);
        assert_eq!(result.conservative_order_cents, 900);
        assert_eq!(result.required_usd_cents, 909);
        assert_eq!(result.projected_position_lots, 10_000);
        assert_eq!(result.projected_position_cents, 900);
        assert_eq!(result.projected_gross_cents, 1_150);
        assert_eq!(result.valid_until, NOW + 5);
    }

    #[test]
    fn cash_includes_fee_buffer() {
        let (p, mut s, o) = fixture();

        s.available_usd_cents = 908;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::InsufficientUsd));
    }

    #[test]
    fn quantity_and_notional_limits_are_inclusive() {
        let (mut p, s, mut o) = fixture();

        o.lots += 1;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::QuantityLimit));

        o.lots -= 1;

        p.products.get_mut(&Asset::Btc).unwrap().max_order_cents = 899;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::OrderNotionalLimit)
        );
    }

    #[test]
    fn cheap_limit_does_not_bypass_risk_mark() {
        let (mut p, s, mut o) = fixture();

        o.limit_ticks = 8_910_000;

        let checked = assess_spot(&p, &s, &o, NOW).unwrap();

        assert_eq!(checked.limit_notional_cents, 891);
        assert_eq!(checked.conservative_order_cents, 900);

        p.products.get_mut(&Asset::Btc).unwrap().max_order_cents = 899;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::OrderNotionalLimit)
        );
    }

    #[test]
    fn collar_boundary_is_exact_on_both_sides() {
        let (mut p, mut s, mut o) = fixture();

        p.max_gross_position_cents = 2_000;

        p.products.get_mut(&Asset::Btc).unwrap().max_order_cents = 1_000;

        s.available_usd_cents = 1_000;

        for ticks in [8_910_000, 9_090_000] {
            o.limit_ticks = ticks;

            assert!(assess_spot(&p, &s, &o, NOW).is_ok());
        }

        for ticks in [8_909_999, 9_090_001] {
            o.limit_ticks = ticks;

            assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::PriceCollar));
        }
    }

    #[test]
    fn position_limit_counts_existing_inventory() {
        let (p, mut s, o) = fixture();

        s.assets.get_mut(&Asset::Btc).unwrap().position_lots = 2_000;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::PositionLimit(Asset::Btc))
        );
    }

    #[test]
    fn gross_limit_counts_other_assets() {
        let (mut p, s, o) = fixture();

        p.max_gross_position_cents = 1_149;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::GrossPositionLimit)
        );
    }

    #[test]
    fn sell_requires_available_settled_inventory() {
        let (p, mut s, mut o) = fixture();

        o.side = Side::Sell;

        let state = s.assets.get_mut(&Asset::Btc).unwrap();

        state.position_lots = 10_000;
        state.available_lots = 9_999;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::InsufficientInventory)
        );

        s.assets.get_mut(&Asset::Btc).unwrap().available_lots = 10_000;

        s.available_usd_cents = 0;

        let checked = assess_spot(&p, &s, &o, NOW).unwrap();

        assert_eq!(checked.projected_position_lots, 0);
        assert_eq!(checked.required_usd_cents, 0);
        assert_eq!(checked.projected_gross_cents, 250);
    }

    #[test]
    fn supports_each_enabled_usd_spot_product() {
        for (asset, symbol, ticks) in [
            (Asset::Btc, "BTC-USD", 9_000_000),
            (Asset::Eth, "ETH-USD", 250_000),
            (Asset::Sol, "SOL-USD", 15_000),
        ] {
            let (mut p, mut s, mut o) = fixture();

            let product = p.products[&Asset::Btc];
            let mut state = s.assets[&Asset::Btc];

            state.mark_ticks = ticks;

            p.products = BTreeMap::from([(asset, product)]);

            s.assets = BTreeMap::from([(asset, state)]);

            o.asset = asset;
            o.limit_ticks = ticks;

            assert_eq!(asset.product(), symbol);

            assert!(assess_spot(&p, &s, &o, NOW).is_ok());
        }
    }

    #[test]
    fn rejects_wrong_portfolio_and_unconfigured_product() {
        let (p, s, mut o) = fixture();

        o.portfolio_id = "wrong".to_owned();

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::WrongPortfolio));

        o.portfolio_id = PORTFOLIO.to_owned();
        o.asset = Asset::Sol;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::UnsupportedProduct)
        );
    }

    #[test]
    fn rejects_disabled_and_invalid_policy() {
        let (mut p, s, o) = fixture();

        p.enabled = false;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::Disabled));

        p.enabled = true;
        p.max_age_seconds = 0;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::InvalidPolicy));
    }

    #[test]
    fn rejects_incomplete_busy_or_mismatched_snapshot() {
        let (p, mut s, o) = fixture();

        s.complete_and_idle = false;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::UnreconciledOrBusy)
        );

        s.complete_and_idle = true;
        s.assets.remove(&Asset::Eth);

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::InvalidSnapshot));
    }

    #[test]
    fn rejects_units_mismatch_and_zero_order_fields() {
        let (p, s, mut o) = fixture();

        o.units.quantity_scale = 7;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::UnitsMismatch));

        o.units = UNITS;
        o.lots = 0;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::InvalidOrder));
    }

    #[test]
    fn validates_all_marks_and_exclusive_expiry() {
        let (p, mut s, o) = fixture();

        assert!(assess_spot(&p, &s, &o, NOW + 4).is_ok());

        assert_eq!(assess_spot(&p, &s, &o, NOW + 5), Err(Reject::StaleEvidence));

        s.assets.get_mut(&Asset::Eth).unwrap().mark_observed_at = NOW + 1;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::FutureEvidence));

        let eth = s.assets.get_mut(&Asset::Eth).unwrap();

        eth.mark_observed_at = NOW;
        eth.mark_ticks = 0;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::InvalidSnapshot));
    }

    #[test]
    fn rejects_checked_arithmetic_overflow() {
        let (mut p, mut s, mut o) = fixture();

        let units = Units {
            quantity_atoms: u64::MAX,
            price_atoms: u64::MAX,
            quantity_scale: 0,
            price_scale: 0,
        };

        let product = p.products.get_mut(&Asset::Btc).unwrap();

        product.units = units;
        product.max_order_lots = u64::MAX;

        s.assets.get_mut(&Asset::Btc).unwrap().units = units;

        o.units = units;
        o.lots = u64::MAX;

        assert_eq!(
            assess_spot(&p, &s, &o, NOW),
            Err(Reject::ArithmeticOverflow)
        );
    }

    #[test]
    fn rejects_available_quantity_greater_than_total() {
        let (p, mut s, o) = fixture();

        s.assets.get_mut(&Asset::Btc).unwrap().available_lots = 1;

        assert_eq!(assess_spot(&p, &s, &o, NOW), Err(Reject::InvalidSnapshot));
    }
}

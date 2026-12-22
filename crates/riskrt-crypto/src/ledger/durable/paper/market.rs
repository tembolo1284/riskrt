//! Construct pre-trade risk snapshots from authoritative
//! paper accounting and independent market evidence.

use std::collections::BTreeMap;

use crate::{AssetState, Policy, Snapshot};

use super::super::super::LedgerView;

use super::{MarketEvidence, PaperError};

pub(super) fn build_snapshot(
    view: &LedgerView,
    policy: &Policy,
    market: &MarketEvidence,
    now: u64,
) -> Result<Snapshot, PaperError> {
    if view.reconciliation_required {
        return Err(PaperError::Halted);
    }

    if view.active_order_id.is_some() {
        return Err(PaperError::Busy);
    }

    if now == 0
        || market.sequence == 0
        || !market.complete
        || market.venue != view.scope.venue
        || market.marks.len() != policy.products.len()
        || view.assets.len() != policy.products.len()
    {
        return Err(PaperError::InvalidMarket);
    }

    let mut assets = BTreeMap::new();

    for (&asset, limits) in &policy.products {
        let balance = view.assets.get(&asset).ok_or(PaperError::InvalidMarket)?;

        let mark = market.marks.get(&asset).ok_or(PaperError::InvalidMarket)?;

        if balance.units != limits.units
            || mark.units != limits.units
            || mark.ticks == 0
            || mark.observed_at == 0
        {
            return Err(PaperError::InvalidMarket);
        }

        assets.insert(
            asset,
            AssetState {
                units: limits.units,

                position_lots: balance.risk_position_lots,

                available_lots: balance.risk_available_lots,

                mark_ticks: mark.ticks,

                mark_observed_at: mark.observed_at,
            },
        );
    }

    Ok(Snapshot {
        version: view.version,

        portfolio_id: view.scope.portfolio_id.clone(),

        // The local paper accounting state is authoritative
        // at this transaction boundary. Individual market
        // observation timestamps remain unchanged.
        observed_at: now,

        complete_and_idle: true,

        available_usd_cents: view.risk_available_usd_cents,

        assets,
    })
}

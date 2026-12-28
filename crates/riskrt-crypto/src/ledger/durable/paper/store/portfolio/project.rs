use super::*;
use crate::{
    LimitUtilization, Policy, Side, USD_ATOMS_PER_CENT as CENT,
    ledger::amount::quote_atoms_ceil,
    limit_utilization,
    math::{buffered, inside_collar, notional},
};
use Reject::ArithmeticOverflow as Overflow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub settled: LimitUtilization,
    pub committed: LimitUtilization,
    pub projected: LimitUtilization,
    pub proposal_delta_cents: u128,
}
fn change([a, b, c]: [u128; 3], cap: u128) -> Result<Change, Reject> {
    Ok(Change {
        settled: limit_utilization(a, cap)?,
        committed: limit_utilization(b, cap)?,
        projected: limit_utilization(c, cap)?,
        proposal_delta_cents: c.checked_sub(b).ok_or(Overflow)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub mark: MarketMark,
    pub committed_lots: u64,
    pub projected_lots: u64,
    pub exposure: Change,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub cut: Cut,
    pub observed: u64,
    pub assessed: u64,
    pub expires: u64,
    pub status: PaperStatus,
    pub open: Option<Commitment>,
    pub buy: Buy,
    pub assets: BTreeMap<Asset, Line>,
    pub gross: Change,
    pub fee_atoms: u128,
    pub required_atoms: u128,
    pub free_after_atoms: Option<u128>,
    pub restrictions: Vec<Reject>,
}

pub(super) fn calculate(
    p: &Policy,
    status: PaperStatus,
    e: &Evidence,
    b: &Buy,
    marks: BTreeMap<Asset, MarketMark>,
    now: u64,
    expires: u64,
) -> Result<Report, Block> {
    let limits = p.products.get(&b.asset).ok_or(Reject::UnsupportedProduct)?;
    if b.units != limits.units {
        return Err(Reject::UnitsMismatch.into());
    }
    let mark = marks[&b.asset].ticks;
    let risk = notional(b.lots, mark.max(b.limit_ticks), b.units)?;
    let fee_atoms = risk
        .checked_mul(u128::from(p.fee_buffer_bps))
        .ok_or(Overflow)?
        .div_ceil(10_000)
        .checked_mul(CENT)
        .ok_or(Overflow)?;
    let required_atoms = quote_atoms_ceil(b.lots, b.limit_ticks, b.units)
        .map_err(|_| Overflow)?
        .checked_add(fee_atoms)
        .ok_or(Overflow)?;
    let minimum = buffered(notional(b.lots, b.limit_ticks, b.units)?, p.fee_buffer_bps)?;
    let v = &status.ledger;
    let free_after_atoms = v.available_usd_atoms.checked_sub(required_atoms);
    let mut restrictions = Vec::new();
    if !p.enabled {
        restrictions.push(Reject::Disabled)
    }
    if !v.is_idle() || v.reconciliation_required {
        restrictions.push(Reject::UnreconciledOrBusy)
    }
    if b.lots > limits.max_order_lots {
        restrictions.push(Reject::QuantityLimit)
    }
    if !inside_collar(b.limit_ticks, mark, p.max_price_deviation_bps) {
        restrictions.push(Reject::PriceCollar)
    }
    if risk > limits.max_order_cents {
        restrictions.push(Reject::OrderNotionalLimit)
    }
    if free_after_atoms.is_none() || minimum > v.risk_available_usd_cents {
        restrictions.push(Reject::InsufficientUsd)
    }
    let mut assets = BTreeMap::new();
    let mut totals = [0u128; 3];
    for (a, m) in marks {
        let u = m.units;
        let mut lots = v.assets[&a].risk_position_lots;
        let mut ticks = m.ticks;
        let settled = notional(lots, ticks, u)?;
        // Fills already sit in inventory. Never give credit for a pending sale.
        if let Some(c) = e.open.first().filter(|c| {
            c.order.asset == a && c.order.side == Side::Buy && c.progress.hold.remaining_lots != 0
        }) {
            lots = lots
                .checked_add(c.progress.hold.remaining_lots)
                .ok_or(Overflow)?;
            ticks = ticks.max(c.order.limit_ticks);
        }
        let committed_lots = lots;
        let committed = notional(lots, ticks, u)?;
        if b.asset == a {
            lots = lots.checked_add(b.lots).ok_or(Overflow)?;
            ticks = ticks.max(b.limit_ticks);
        }
        let values = [settled, committed, notional(lots, ticks, u)?];
        for (sum, x) in totals.iter_mut().zip(values) {
            *sum = sum.checked_add(x).ok_or(Overflow)?
        }
        let exposure = change(values, p.products[&a].max_position_cents)?;
        if exposure.projected.is_breached() {
            restrictions.push(Reject::PositionLimit(a))
        }
        assets.insert(
            a,
            Line {
                mark: m,
                committed_lots,
                projected_lots: lots,
                exposure,
            },
        );
    }
    let gross = change(totals, p.max_gross_position_cents)?;
    if gross.projected.is_breached() {
        restrictions.push(Reject::GrossPositionLimit)
    }
    Ok(Report {
        cut: e.cut.clone(),
        observed: e.observed,
        assessed: now,
        expires,
        status,
        open: e.open.first().cloned(),
        buy: b.clone(),
        assets,
        gross,
        fee_atoms,
        required_atoms,
        free_after_atoms,
        restrictions,
    })
}

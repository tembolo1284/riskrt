//! One synthetic BTC-USD market buy. No SpotOrder or execution authority.
//! The caller binds the identity and persists the single-use transition.
use super::{ApprovalRequest, valid_identifier};
use crate::{Asset::Btc, Policy, Reject, Snapshot, Units, math, summarize_portfolio};

const PAPER: &str = "11111111-1111-4111-8111-111111111111";
const UNITS: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub principal_cents: u64,
    pub fee_cents: u64,
    pub quote_cents: u64,
    pub bid_ticks: u64,
    pub ask_ticks: u64,
    pub preview_id: String,
}

/// Stress quantities and prices are never order parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Review {
    pub held_cents: u128,
    pub stress_lots: u64,
    pub stress_cents: u128,
    pub projected_gross_cents: u128,
    pub expires_ms: u64,
}

fn check(p: &Policy, x: &Snapshot, q: &Quote, now_ms: u64) -> Result<Review, Reject> {
    use Reject::*;
    if !p.enabled {
        return Err(Disabled);
    }
    if p.portfolio_id != PAPER {
        return Err(WrongPortfolio);
    }
    let start = summarize_portfolio(p, x, now_ms / 1000)?;
    if start.has_limit_breach()
        || x.observed_at == 0
        || x.assets
            .values()
            .any(|a| a.mark_observed_at != x.observed_at)
    {
        return Err(InvalidSnapshot);
    }
    let lim = p.products.get(&Btc).ok_or(UnsupportedProduct)?;
    if lim.units != UNITS {
        return Err(UnitsMismatch);
    }
    if p.fee_buffer_bps != 100 {
        return Err(InvalidPolicy);
    }
    let principal = u128::from(q.principal_cents);
    let held = math::buffered(principal, p.fee_buffer_bps)?;
    if principal != 4000
        || q.principal_cents.checked_add(q.fee_cents) != Some(q.quote_cents)
        || u128::from(q.quote_cents) > held
        || !valid_identifier(&q.preview_id)
    {
        return Err(InvalidOrder);
    }
    if x.available_usd_cents < held {
        return Err(InsufficientUsd);
    }
    let btc = x.assets[&Btc];
    let band = p.max_price_deviation_bps;
    if q.bid_ticks == 0
        || q.bid_ticks >= q.ask_ticks
        || ![q.bid_ticks, q.ask_ticks]
            .into_iter()
            .all(|v| math::inside_collar(v, btc.mark_ticks, band))
    {
        return Err(PriceCollar);
    }
    let mark = u128::from(btc.mark_ticks);
    let width = u128::from(band);
    let low = mark * (10000 - width) / 10000;
    if low == 0 {
        return Err(PriceCollar);
    }
    let high =
        u64::try_from((mark * (10000 + width)).div_ceil(10000)).map_err(|_| ArithmeticOverflow)?;
    let lots = u64::try_from((u128::from(q.quote_cents) * 100_000_000).div_ceil(low))
        .map_err(|_| ArithmeticOverflow)?;
    if lots > lim.max_order_lots {
        return Err(QuantityLimit);
    }
    let cost = math::notional(lots, high, UNITS)?;
    if cost > lim.max_order_cents {
        return Err(OrderNotionalLimit);
    }
    let position = btc
        .position_lots
        .checked_add(lots)
        .ok_or(ArithmeticOverflow)?;
    let after = math::notional(position, high, UNITS)?;
    if after > lim.max_position_cents {
        return Err(PositionLimit(Btc));
    }
    let before = start.assets[&Btc].exposure.marked_position_cents;
    let gross = start
        .gross_marked_cents()
        .checked_sub(before)
        .and_then(|n| n.checked_add(after))
        .ok_or(ArithmeticOverflow)?;
    if gross > p.max_gross_position_cents {
        return Err(GrossPositionLimit);
    }
    Ok(Review {
        held_cents: held,
        stress_lots: lots,
        stress_cents: cost,
        projected_gross_cents: gross,
        expires_ms: start
            .valid_until
            .checked_mul(1000)
            .ok_or(ArithmeticOverflow)?,
    })
}

/// One-use in memory. Rebuilding the same trial requires an external journal.
#[derive(Debug)]
pub struct PaperApproval<'a> {
    policy: &'a Policy,
    original: &'a Snapshot,
    request: &'a ApprovalRequest,
    terms: Quote,
    issued_ms: u64,
    review: Review,
    consumed: bool,
}

pub fn approve<'a>(
    p: &'a Policy,
    x: &'a Snapshot,
    request: &'a ApprovalRequest,
    q: Quote,
    now_ms: u64,
) -> Result<PaperApproval<'a>, Reject> {
    use Reject::*;
    if !request.valid_identity() || request.leg_id != "paper-btc-usd-buy" {
        return Err(InvalidOrder);
    }
    let mut review = check(p, x, &q, now_ms)?;
    let deadline = request
        .requested_expires_at
        .checked_mul(1000)
        .ok_or(ArithmeticOverflow)?;
    review.expires_ms = review
        .expires_ms
        .min(deadline)
        .min(now_ms.checked_add(5000).ok_or(ArithmeticOverflow)?);
    if now_ms >= review.expires_ms {
        return Err(StaleEvidence);
    }
    Ok(PaperApproval {
        policy: p,
        original: x,
        request,
        terms: q,
        issued_ms: now_ms,
        review,
        consumed: false,
    })
}

impl PaperApproval<'_> {
    pub fn review(&self) -> Review {
        self.review
    }

    /// Recheck the entire portfolio under the original policy and deadline.
    pub fn consume(
        &mut self,
        p: &Policy,
        x: &Snapshot,
        request: &ApprovalRequest,
        q: &Quote,
        now_ms: u64,
    ) -> Result<Review, Reject> {
        use Reject::*;
        let old = self.original;
        let initial = &self.terms;
        if self.consumed
            || self.request != request
            || q.preview_id == initial.preview_id
            || q.principal_cents != initial.principal_cents
            || q.fee_cents != initial.fee_cents
            || q.quote_cents != initial.quote_cents
            || q.ask_ticks != initial.ask_ticks
        {
            return Err(InvalidOrder);
        }
        if p != self.policy {
            return Err(InvalidPolicy);
        }
        if now_ms <= self.issued_ms
            || now_ms >= self.review.expires_ms
            || x.version <= old.version
            || x.observed_at <= self.issued_ms / 1000
        {
            return Err(StaleEvidence);
        }
        let mut checked = check(p, x, q, now_ms)?;
        if x.available_usd_cents != old.available_usd_cents
            || old.assets.iter().any(|(id, a)| {
                let b = x.assets[id];
                (b.position_lots, b.available_lots) != (a.position_lots, a.available_lots)
            })
        {
            return Err(InvalidSnapshot);
        }
        checked.expires_ms = checked.expires_ms.min(self.review.expires_ms);
        self.consumed = true;
        Ok(checked)
    }
}

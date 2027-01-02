//! Historical passive BTC buy with two contingent reduce-only sells.
use super::super::{Bid, Sample, U, ladder, sizing::Long};
use super::{Book, Fault};
use crate::{
    Asset, exact_quote_atoms,
    ledger::durable::paper::{
        PaperCoordinator,
        portfolio::{self, Buy, Cut, Evidence},
    },
    math::notional,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Both sells share the entry as parent. Lots E8, price in cents.
pub struct Sell {
    pub id: u128,
    pub parent: u128,
    pub sibling: u128,
    pub reduce_only: bool,
    pub lots: u64,
    pub cents: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// One passive BTC-USD buy. Stop is a trigger and target is a limit.
pub struct Plan {
    pub id: u128,
    pub history: u128,
    pub cut: Cut,
    pub session: u64,
    pub sequence: u64,
    pub expires_ns: u64,
    pub ask_cents: u64,
    pub ask_e8: u64,
    pub entry: u128,
    pub lots: u64,
    pub limit_cents: u64,
    pub stop: Sell,
    pub target: Sell,
}
/// Independent spot evidence and the desk's adverse stop adjustment.
#[derive(Clone, Copy)]
pub struct Checks<'a> {
    pub portfolio: &'a Evidence,
    pub slip_cents: u64,
}
#[derive(Debug)]
pub enum Hold {
    Market,
    Binding,
    Links,
    Terms,
    Overflow,
    Book(Fault),
    Portfolio(portfolio::Block),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    BidDepth,
    AskDepth,
    TargetCap,
    Trade,
    Aggregate,
    Day,
    Week,
}
#[derive(Debug, PartialEq, Eq)]
/// USD18. Target net is proceeds after exit fees, before entry costs.
pub struct Report {
    pub plan: Plan,
    pub risk: ladder::Review,
    pub impact: portfolio::Report,
    pub bid: Bid,
    pub target_net: u128,
    pub stop_loss: u128,
    pub blocks: Vec<Block>,
    pub max_lots: Option<u64>,
}
impl Report {
    /// Historical fit only. Never an approval or a reservation.
    pub fn fits(&self) -> bool {
        self.risk.fits()
            && self.blocks.is_empty()
            && self.impact.restrictions.is_empty()
            && self.max_lots.is_some_and(|n| self.plan.lots <= n)
    }
}
impl Book<'_> {
    /// Trusted adapter supplies the current sample, ask (cents, E8) and stress in cents.
    pub fn review_bracket(
        &self,
        p: &PaperCoordinator,
        s: &Sample,
        ask: (u64, u64),
        checks: Checks<'_>,
        x: &Plan,
    ) -> Result<Report, Hold> {
        use Hold::*;
        let Checks {
            portfolio: evidence,
            slip_cents,
        } = checks;
        let w = &s.w;
        let q = &s.q;
        let ids = [x.id, x.entry, x.stop.id, x.target.id];
        if x.history != self.h.p.history
            || x.cut != w.cut
            || x.session != q.session
            || x.sequence != q.sequence
            || x.expires_ns <= q.now
            || x.expires_ns > q.until
            || ask != (x.ask_cents, x.ask_e8)
            || ask.0 <= q.cents
            || ask.1 == 0
        {
            return Err(Binding);
        }
        if ids
            .iter()
            .enumerate()
            .any(|(i, id)| *id == 0 || ids[..i].contains(id))
            || [x.stop, x.target]
                .iter()
                .any(|a| !a.reduce_only || a.parent != x.entry || a.lots != x.lots)
            || x.stop.sibling != x.target.id
            || x.target.sibling != x.stop.id
        {
            return Err(Links);
        }
        if x.lots == 0
            || slip_cents == 0
            || x.stop.cents <= slip_cents
            || x.stop.cents >= x.limit_cents
            || x.limit_cents > q.cents
            || x.target.cents <= ask.0
        {
            return Err(Terms);
        }
        let policy = &p.state.policy;
        let limits = policy.products.get(&Asset::Btc).ok_or(Binding)?;
        let buy = u16::try_from(policy.fee_buffer_bps).map_err(|_| Terms)?;
        let sell = self.h.p.exit_bps;
        let risk = self
            .review_long(
                s,
                Long {
                    lots: x.lots,
                    entry_cents: x.limit_cents,
                    stop_cents: x.stop.cents,
                    slip_cents,
                    target_cents: x.target.cents,
                    fees_bps: Some([buy, sell]),
                },
            )
            .map_err(Book)?;
        let sec = 1_000_000_000;
        if evidence.observed != w.observed_ns / sec
            || !matches!(evidence.rows.as_slice(), [r] if r.mark.ticks == ask.0 && r.mark.observed_at == q.book / sec)
        {
            return Err(Binding);
        }
        let a = risk.estimate;
        // E8 times cents in USD18 leaves four exact digits for fee basis points.
        let per_lot = (a.stop_gross - a.exit_fee) / u128::from(x.lots);
        let probe = |lots: u64| -> Result<_, Hold> {
            let order = Buy {
                id: x.id.to_string(),
                asset: Asset::Btc,
                units: U,
                lots,
                limit_ticks: x.limit_cents,
            };
            let r = p
                .portfolio_impact(&x.cut, evidence, &order, q.now / sec)
                .map_err(Portfolio)?;
            let proceeds = per_lot.checked_mul(lots.into()).ok_or(Overflow)?;
            // Replace the linear entry fee with the full rounded policy buffer.
            let loss = r.required_atoms.checked_sub(proceeds).ok_or(Overflow)?;
            let target = notional(lots, x.target.cents, U).map_err(|_| Overflow)?;
            let mut blocks = Vec::new();
            use Block::*;
            for (bad, why) in [
                (lots > q.size_e8, BidDepth),
                (lots > ask.1, AskDepth),
                (target > limits.max_order_cents, TargetCap),
                (loss > a.budget, Trade),
                (loss > risk.aggregate_left, Aggregate),
                (risk.day_left.is_some_and(|n| loss > n), Day),
                (risk.week_left.is_some_and(|n| loss > n), Week),
            ] {
                if bad {
                    blocks.push(why)
                }
            }
            Ok((r, loss, blocks))
        };
        let (impact, stop_loss, blocks) = probe(x.lots)?;
        let gross = exact_quote_atoms(x.lots, x.target.cents, U).map_err(|_| Overflow)?;
        let target_net = gross - gross / 10000 * u128::from(sell);
        // All checks are constant or monotone on positive lots at this frozen cut.
        let max_lots = if let Some(cap) = risk.max_lots {
            let mut low = 0;
            let representable = u128::MAX / (u128::from(x.target.cents) * 100_000_000);
            let mut high = cap
                .min(q.size_e8)
                .min(ask.1)
                .min(limits.max_order_lots)
                .min(u64::try_from(representable).unwrap_or(u64::MAX));
            while low < high {
                let n = low + (high - low).div_ceil(2);
                let (r, _, b) = probe(n)?;
                if r.restrictions.is_empty() && b.is_empty() {
                    low = n
                } else {
                    high = n - 1
                }
            }
            Some(low)
        } else {
            None
        };
        Ok(Report {
            plan: x.clone(),
            risk,
            impact,
            bid: q.clone(),
            target_net,
            stop_loss,
            blocks,
            max_lots,
        })
    }
}

pub mod decisions;

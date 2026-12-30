//! Require both terminal orders and the same independently pinned sources.
use super::super::{EndKind, PairFill};
use super::{
    Config, Error, Evidence, Issuer, LedgerEnvironment, LedgerScope, LegEnd, LinearContractSpec,
    Report, Result, Role, asset, difference, price, put, text,
};
use crate::{Asset, Units};
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Market {
    Spot(Asset, Units),
    Linear(LinearContractSpec),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderCut {
    pub scope: LedgerScope,
    pub market: Market,
    pub approval_id: (u128, u64),
    pub sequence: u64,
    pub signed_quantity: i64,
    pub end: LegEnd,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Combined {
    pub original: Report,
    pub hedge: Report,
    pub debit: u128,
    pub credit: u128,
    pub net: i128,
    pin: Vec<u8>,
}
impl Combined {
    pub fn checkpoint(&self) -> &[u8] {
        &self.pin
    }
}

type Input<'a> = Evidence<'a, OrderCut>;

fn review(x: Input<'_>, expected: OrderCut, fills: &[PairFill], quote: u128) -> Result<Report> {
    let c = &expected;
    if x.fees.cut != expected || x.cash.cut != expected {
        return Err(Error::Binding);
    }
    let mut b = b"R11O1 paper USD18".to_vec();
    for s in [&c.scope.venue, &c.scope.account_id, &c.scope.portfolio_id] {
        text(&mut b, s)
    }
    let (u, expiry) = match &c.market {
        Market::Spot(a, u) => {
            put!(b, 0u8, asset(*a));
            (*u, None)
        }
        Market::Linear(k) => {
            put!(b, 1u8, asset(k.asset), k.kind.expires_at().unwrap_or(0));
            text(&mut b, &k.instrument_id.venue);
            text(&mut b, &k.instrument_id.product_id);
            (k.units, k.kind.expires_at())
        }
    };
    let e = c.end;
    put!(
        b,
        u.quantity_atoms,
        u.quantity_scale,
        u.price_atoms,
        u.price_scale,
        c.approval_id.0,
        c.approval_id.1,
        c.sequence,
        c.signed_quantity,
        e.kind as u8,
        e.use_sequence,
        e.order_id,
        e.cancelled,
        e.at_ns
    );
    b.extend(e.digest);
    put!(b, x.sources[0], x.sources[1], fills.len() as u64);
    price(&x, fills, u, expiry, quote, b)
}

impl Issuer {
    /// Use complete, independently authenticated fee and cash records for each order.
    pub fn hedged_fees(&self, now: u64, original: Input<'_>, hedge: Input<'_>) -> Result<Combined> {
        let s = self.current(now)?;
        let t = s.closed.as_ref().ok_or(Error::NotFinal)?;
        let h = s.execution.receipt.as_ref().ok_or(Error::NotFinal)?;
        let record = s.hedge.as_ref().ok_or(Error::NotFinal)?;
        let q = &record.approval.request;
        let p = &t.balances.event.package;
        let [a, b] = original.sources;
        if a == 0
            || b == 0
            || a == b
            || original.sources != hedge.sources
            || p.scope.environment != LedgerEnvironment::Paper
            || s.progress.sequence != h.sequence
            || h.original_sequence != t.exposure.sequence
            || h.role != q.role
            || t.unresolved_hedge.as_ref() != Some(&h.used)
            || record.used.as_ref() != Some(&h.used)
        {
            return Err(Error::Binding);
        }
        let u = &s.config.opening.universe;
        let change = &p.change;
        let spot = Market::Spot(
            change.asset,
            *u.spot.get(&change.asset).ok_or(Error::Binding)?,
        );
        let linear = Market::Linear(
            u.linear
                .get(&change.instrument_id)
                .ok_or(Error::Binding)?
                .clone(),
        );
        let (i, role, first, second, qty, leg) = match h.role {
            Role::Linear => (
                0,
                Role::Spot,
                spot,
                linear,
                change.spot_lots_delta,
                t.exposure.spot,
            ),
            Role::Spot => (
                1,
                Role::Linear,
                linear,
                spot,
                change.contracts_delta,
                t.exposure.linear,
            ),
        };
        let fills = self.recorded_fills(role, now)?;
        let unused = t.ends[1 - i];
        if unused.kind != EndKind::Unused
            || fills.is_empty()
            || t.ends[i].order_id == h.end.order_id
        {
            return Err(Error::Binding);
        }
        let original = review(
            original,
            OrderCut {
                scope: p.scope.clone(),
                market: first,
                approval_id: t.exposure.approval_id,
                sequence: t.exposure.sequence,
                signed_quantity: qty,
                end: t.ends[i],
            },
            fills,
            leg.quote_atoms,
        )?;
        let hedge = review(
            hedge,
            OrderCut {
                scope: p.scope.clone(),
                market: second,
                approval_id: h.used.approval_id,
                sequence: h.sequence,
                signed_quantity: q.signed_quantity,
                end: h.end,
            },
            &s.execution.fills,
            h.leg.quote_atoms,
        )?;
        let (mut fees, mut cash) = (BTreeSet::new(), BTreeSet::new());
        for (f, m) in original.rows().iter().chain(hedge.rows()) {
            if !fees.insert(f.id) || !cash.insert(m.id) {
                return Err(Error::Identity);
            }
        }
        let debit = original
            .debit
            .checked_add(hedge.debit)
            .ok_or(Error::Overflow)?;
        let credit = original
            .credit
            .checked_add(hedge.credit)
            .ok_or(Error::Overflow)?;
        let net = difference(credit, debit).map_err(|_| Error::Overflow)?;
        let mut pin = b"R11H1 paper USD18".to_vec();
        pin.extend(unused.digest);
        text(&mut pin, &h.used.attempt_id);
        text(
            &mut pin,
            s.execution
                .ack
                .as_ref()
                .map_or("", |v| v.reference.as_str()),
        );
        put!(pin, h.used.at_ns, t.at_ns, h.at_ns);
        for r in [&original, &hedge] {
            put!(pin, r.pin.len() as u64);
            pin.extend(&r.pin)
        }
        put!(pin, debit, credit, net);
        self.current(now)?;
        Ok(Combined {
            original,
            hedge,
            debit,
            credit,
            net,
            pin,
        })
    }
}
impl Config {
    /// Rebuild the entire package under read-only locks and check the external pin.
    pub fn replay_hedged_fees(
        &self,
        path: &Path,
        now: u64,
        original: Input<'_>,
        hedge: Input<'_>,
        pin: &[u8],
    ) -> Result<Combined> {
        let r = self
            .load(path, hedge.fees.cut.sequence, false, false)?
            .hedged_fees(now, original, hedge)?;
        if r.checkpoint() != pin {
            return Err(Error::Checkpoint);
        }
        Ok(r)
    }
}

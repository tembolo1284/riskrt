//! Read-only reconciliation of one signed funding series and one fee archive.
use super::{Movement, Registry};
use riskrt_crypto::{
    LedgerScope, USD_SCALE,
    collateral::durable::packages::fees::{
        self, Statement,
        registry::{
            Claim, Policy,
            cash::{Anchor, Balance, Line},
        },
    },
    funding::State,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path};

pub struct Fees<'a> {
    pub policy: &'a Policy,
    pub paths: [&'a Path; 2],
    pub archive: &'a [Claim],
    pub anchor: Anchor,
    pub account: &'a Statement<Line, Balance>,
}
#[derive(Clone, Debug)]
pub struct Cut {
    pub scope: LedgerScope,
    pub fee_history: u128,
    pub funding_history: u128,
    pub version: u64,
    pub as_of_ns: u64,
    pub opening: u128,
    pub closing: u128,
}
/// Independent statement order. Each fee package settles atomically.
#[derive(Clone, Debug)]
pub enum Step {
    Package((u128, u64), Vec<Line>),
    Funding(Movement),
}
pub type Account = Statement<Step, Cut>;

#[derive(Debug)]
pub enum Error {
    Funding(super::Error),
    FeeEvidence(fees::Error),
    Suspended,
    Binding,
    Coverage,
    Identity,
    Totals,
    Overflow,
    Checkpoint,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "joint cash review: {self:?}")
    }
}
impl std::error::Error for Error {}
use Error::*;
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    debit: u128,
    credit: u128,
    net: i128,
    closing: u128,
    pin: [u8; 32],
}
impl Report {
    /// Gross debits, gross credits, signed net and closing cash in USD18.
    pub fn totals(&self) -> (u128, u128, i128, u128) {
        (self.debit, self.credit, self.net, self.closing)
    }
    pub fn checkpoint(&self) -> [u8; 32] {
        self.pin
    }
    pub fn verify(&self, pin: &[u8]) -> Result<(), Error> {
        if pin != self.pin {
            return Err(Checkpoint);
        }
        Ok(())
    }
}

impl Registry {
    /// Retain both accounting anchors and authenticate both statements externally.
    /// Supply Unix nanoseconds. The receiver holds the signed funding history.
    pub fn joint_cash(
        &self,
        f: Fees<'_>,
        a: Anchor,
        s: &Account,
        now: u64,
    ) -> Result<Report, Error> {
        if self.suspended().map_err(Funding)? {
            return Err(Suspended);
        }
        let t = self.view().map_err(Funding)?;
        let series = &self.trust.series;
        let first = &series.first;
        let w = &first.window;
        let p = f.policy;
        let c = &s.cut;
        if c.scope != w.scope
            || p.scope != c.scope
            || p.history != c.fee_history
            || series.history != c.funding_history
            || series.history == p.history
            || p.sources[1] != first.cash_source
            || p.sources[0] == first.funding_source
            || [
                0,
                p.sources[0],
                first.funding_source,
                first.cash_source,
                f.anchor.source,
            ]
            .contains(&a.source)
            || f.anchor.source == first.funding_source
            || a.source != s.source
            || a.version == 0
            || a.version != c.version
            || a.opening != c.opening
            || s.state != State::Settled
            || s.currency != "USD"
            || s.scale != USD_SCALE
            || c.as_of_ns != f.account.cut.as_of_ns
            || now
                .checked_sub(c.as_of_ns)
                .is_none_or(|age| age > a.max_age_ns)
        {
            return Err(Binding);
        }
        let after = w.after.checked_mul(1_000_000_000).ok_or(Overflow)?;
        let elapsed = (c.as_of_ns / 1_000_000_000)
            .checked_sub(w.after)
            .ok_or(Coverage)?;
        if t.count == 0
            || elapsed / w.interval != t.count as u64
            || f.archive.len() > 4096
            || s.rows.len() != t.count + f.archive.len()
        {
            return Err(Coverage);
        }
        let book = p
            .reconcile_cash(f.paths[0], f.paths[1], f.archive, f.anchor, f.account, now)
            .map_err(FeeEvidence)?;
        let b = book.totals();
        let debit = b.debit.checked_add(t.debit).ok_or(Overflow)?;
        let credit = b.credit.checked_add(t.credit).ok_or(Overflow)?;
        let net = b.net.checked_add(t.net).ok_or(Overflow)?;
        if (s.debit, s.credit) != (debit, credit) {
            return Err(Totals);
        }
        let mut ids: BTreeSet<_> = book.lines().iter().map(|l| l.cash.id).collect();
        let mut hash = Sha256::new();
        hash.update(b"R11J1 paper USD18\0");
        macro_rules! put {
    ($($v:expr),*) => { $(hash.update(($v).to_be_bytes());)* };
}
        put!(book.checkpoint().len() as u64);
        hash.update(book.checkpoint());
        for key in self.trust.keys() {
            hash.update(key)
        }
        hash.update([u8::from(self.trust.reviewer.is_some())]);
        if let Some(k) = self.trust.reviewer {
            hash.update(k.to_bytes())
        }
        let k = &w.contract;
        let u = k.units;
        put!(
            series.history,
            first.funding_source,
            first.cash_source,
            w.after,
            w.through,
            w.interval,
            u.quantity_atoms,
            u.quantity_scale,
            u.price_atoms,
            u.price_scale,
            a.source,
            a.version,
            a.opening,
            a.max_age_ns,
            f.anchor.max_age_ns,
            c.as_of_ns,
            c.closing,
            debit,
            credit,
            net
        );
        for name in [k.instrument_id.product_id.as_str(), k.asset.product()] {
            put!(name.len() as u64);
            hash.update(name.as_bytes())
        }
        let mut balance = c.opening;
        let mut end = w.after;
        let mut claims = f.archive.iter();
        for row in &s.rows {
            let amount = match row {
                Step::Package(key, lines) => {
                    hash.update([1]);
                    claims
                        .next()
                        .ok_or(Coverage)?
                        .settlement(*key, lines, after)
                        .map_err(FeeEvidence)?
                }
                Step::Funding(m) => {
                    end = end.checked_add(w.interval).ok_or(Overflow)?;
                    if m.payment.end != end
                        || self
                            .store
                            .event(end)
                            .map_err(super::Error::from)
                            .map_err(Funding)?
                            != Some(m)
                    {
                        return Err(Coverage);
                    }
                    if m.id.parse::<u128>().is_ok_and(|id| !ids.insert(id)) {
                        return Err(Identity);
                    }
                    hash.update([2]);
                    put!(m.payment.start, end, m.payment.usd_atoms);
                    for name in [&m.id, &m.payment.id] {
                        put!(name.len() as u64);
                        hash.update(name.as_bytes())
                    }
                    m.payment.usd_atoms
                }
            };
            balance = balance.checked_add_signed(amount).ok_or(Overflow)?;
        }
        if claims.next().is_some() || end != t.through {
            return Err(Coverage);
        }
        if balance != c.closing || c.opening.checked_add_signed(net) != Some(balance) {
            return Err(Totals);
        }
        self.view().map_err(Funding)?;
        Ok(Report {
            debit,
            credit,
            net,
            closing: balance,
            pin: hash.finalize().into(),
        })
    }
}

//! Reconstruct an isolated paper fee account. No spendable balances.
use super::super::{Cash, Report, Statement};
use super::{Claim, Error, LedgerScope, Policy, Registry, Result, Totals, put, text};
use crate::{USD_SCALE, funding::State};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub approval: (u128, u64),
    pub cash: Cash,
}
pub(super) fn lines(approval: (u128, u64), r: &Report) -> impl Iterator<Item = Line> {
    r.rows()
        .iter()
        .map(move |&(_, cash)| Line { approval, cash })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    Cash,
    FeeExpense,
    RebateIncome,
}
impl Line {
    /// Debit account, credit account, unsigned USD18 magnitude. Zero is evidence only.
    pub fn posting(&self) -> Option<(Account, Account, u128)> {
        use Account::*;
        let n = self.cash.atoms;
        match n.cmp(&0) {
            std::cmp::Ordering::Less => Some((FeeExpense, Cash, n.unsigned_abs())),
            std::cmp::Ordering::Greater => Some((Cash, RebateIncome, n.unsigned_abs())),
            std::cmp::Ordering::Equal => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Balance {
    pub scope: LedgerScope,
    pub history: u128,
    pub sources: [u64; 2],
    pub packages: usize,
    pub version: u64,
    pub as_of_ns: u64,
    pub opening: u128,
    pub closing: u128,
}
/// Independently retained accounting source, exact version, opening USD18 and freshness limit.
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub source: u64,
    pub version: u64,
    pub opening: u128,
    pub max_age_ns: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Book {
    lines: Vec<Line>,
    totals: Totals,
    closing: u128,
    pin: Vec<u8>,
}
impl Book {
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }
    pub fn totals(&self) -> Totals {
        self.totals
    }
    pub fn closing(&self) -> u128 {
        self.closing
    }
    pub fn checkpoint(&self) -> &[u8] {
        &self.pin
    }
    pub fn verify(&self, retained: &[u8]) -> Result<()> {
        if self.pin != retained {
            return Err(Error::Checkpoint);
        }
        Ok(())
    }
}

impl Policy {
    /// Authenticate all sources externally. Supply the complete accepted archive in order.
    /// Use Unix nanoseconds. Each package changes this isolated account atomically.
    pub fn reconcile_cash(
        &self,
        primary: &Path,
        copy: &Path,
        archive: &[Claim],
        a: Anchor,
        s: &Statement<Line, Balance>,
        now_ns: u64,
    ) -> Result<Book> {
        if archive.len() > 4096 || s.rows.len() > self.max_rows {
            return Err(Error::Capacity);
        }
        let c = &s.cut;
        if a.source == 0
            || self.sources.contains(&a.source)
            || s.source != a.source
            || s.currency != "USD"
            || s.scale != USD_SCALE
            || s.state != State::Settled
            || c.scope != self.scope
            || c.history != self.history
            || c.sources != self.sources
            || c.opening != a.opening
            || a.version == 0
            || c.version != a.version
            || c.as_of_ns == 0
            || now_ns
                .checked_sub(c.as_of_ns)
                .is_none_or(|age| age > a.max_age_ns)
            || archive.iter().any(|x| x.last_ns > c.as_of_ns)
        {
            return Err(Error::Binding);
        }
        if archive.is_empty() || c.packages != archive.len() {
            return Err(Error::Coverage);
        }
        let registry = Registry::open(primary, copy, self.clone(), Some(archive), false)?;
        let t = registry.totals()?;
        if s.rows.len() != t.rows {
            return Err(Error::Coverage);
        }
        if (s.debit, s.credit) != (t.debit, t.credit) {
            return Err(Error::Totals);
        }
        let mut rows = BTreeMap::new();
        for &l in &s.rows {
            if rows.insert(l.cash.id, l).is_some() {
                return Err(Error::Identity);
            }
        }
        let mut pin = b"R11C1 paper USD18".to_vec();
        for name in [&c.scope.venue, &c.scope.account_id, &c.scope.portfolio_id] {
            text(&mut pin, name)
        }
        put!(
            pin,
            c.history,
            self.max_rows as u64,
            c.sources[0],
            c.sources[1],
            s.source,
            c.version,
            c.as_of_ns,
            c.opening,
            c.closing,
            t.packages as u64,
            t.rows as u64,
            t.debit,
            t.credit,
            t.net
        );
        let mut closing = c.opening;
        let mut lines = Vec::with_capacity(t.rows);
        for x in archive {
            for &l in &x.lines {
                if rows.remove(&l.cash.id) != Some(l) {
                    return Err(Error::Mismatch);
                }
                lines.push(l)
            }
            closing = closing
                .checked_add_signed(
                    super::difference(x.credit, x.debit).map_err(|_| Error::Overflow)?,
                )
                .ok_or(Error::Overflow)?;
            put!(pin, x.pin.len() as u64);
            pin.extend_from_slice(&x.pin);
        }
        if closing != c.closing || c.opening.checked_add_signed(t.net) != Some(closing) {
            return Err(Error::Totals);
        }
        registry.check(false)?;
        Ok(Book {
            lines,
            totals: t,
            closing,
            pin,
        })
    }
}

impl Claim {
    /// Verify one complete package in canonical order, including any hedge.
    /// The lower cut is exclusive and applies to the last terminal report.
    pub fn settlement(&self, key: (u128, u64), lines: &[Line], after_ns: u64) -> Result<i128> {
        if self.key != key || self.lines != lines || self.last_ns <= after_ns {
            return Err(Error::Mismatch);
        }
        super::difference(self.credit, self.debit).map_err(|_| Error::Overflow)
    }
}

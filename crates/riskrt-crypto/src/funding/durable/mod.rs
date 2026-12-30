//! Offline evidence for one paper series. No balance or hold changes.
mod disk;
mod review;
use super::{
    Cut, Error, LedgerEnvironment, LinearContractKind, MAX_FUNDING_EVENTS, Movement, Payment,
    Statement, difference, reconcile, valid,
};
use crate::ledger::durable::reservations;
use disk::Pair;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const LIMIT: usize = 65536;

#[derive(Debug)]
pub enum Failure {
    Review(Error),
    Storage(reservations::Error),
    Diverged,
    Rollback,
    Poisoned,
    Suspended,
}
impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Review(e)
    }
}
impl From<reservations::Error> for Failure {
    fn from(e: reservations::Error) -> Self {
        Self::Storage(e)
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "funding registry: {self:?}")
    }
}
impl std::error::Error for Failure {}
type Result<T> = std::result::Result<T, Failure>;

/// Retain outside both directories. Never reuse a history ID.
#[derive(Clone, Debug)]
pub struct Series {
    pub history: u128,
    pub first: Cut,
}
impl Series {
    fn header(&self) -> Result<String> {
        let c = &self.first;
        let w = &c.window;
        let s = &w.scope;
        let k = &w.contract;
        let u = k.units;
        if self.history == 0
            || !s.is_valid()
            || s.environment != LedgerEnvironment::Paper
            || k.validate().is_err()
            || k.kind != LinearContractKind::Perpetual
            || k.instrument_id.venue != s.venue
            || c.funding_source == 0
            || c.cash_source == 0
            || c.funding_source == c.cash_source
        {
            return Err(Error::Binding.into());
        }
        if w.after == 0
            || w.through <= w.after
            || w.interval == 0
            || !(w.through - w.after).is_multiple_of(w.interval)
            || (w.through - w.after) / w.interval > MAX_FUNDING_EVENTS as u64
        {
            return Err(Error::Period.into());
        }
        Ok(format!(
            "paper USD18 {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            self.history,
            s.venue,
            s.account_id,
            s.portfolio_id,
            k.instrument_id.product_id,
            k.asset.product(),
            u.quantity_atoms,
            u.quantity_scale,
            u.price_atoms,
            u.price_scale,
            w.after,
            w.through,
            w.interval,
            c.funding_source,
            c.cash_source
        ))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub count: usize,
    pub through: u64,
    pub debit: u128,
    pub credit: u128,
    pub net: i128,
}

/// Opaque claims only. The funding adapter must verify reviewer authority.
pub struct ReviewPolicy {
    pub reviewer: [u8; 32],
    pub decision: Option<[u8; 80]>,
}

pub struct Store {
    series: Series,
    files: Pair,
    guard: Option<review::Guard>,
    totals: Totals,
    events: BTreeMap<u64, Movement>,
    payments: BTreeSet<String>,
    cash: BTreeSet<String>,
    failed: bool,
}

impl Store {
    pub fn create(root: &Path, retained: &Path, series: Series) -> Result<Self> {
        Self::load(root, retained, series, None, None)
    }
    /// Minimum is the externally retained count of unique periods.
    pub fn recover(
        root: &Path,
        retained: &Path,
        series: Series,
        minimum: usize,
        now: u64,
    ) -> Result<Self> {
        Self::load(root, retained, series, Some((minimum, now)), None)
    }
    /// Signed profile. The adapter verifies both signatures and retains the
    /// disputed delivery externally. None for pin means create once.
    pub fn guarded(
        root: &Path,
        retained: &Path,
        series: Series,
        keys: [[u8; 32]; 2],
        pin: Option<(usize, u64)>,
        dispute: Option<[u8; 128]>,
    ) -> Result<Self> {
        Self::open_signed(root, retained, series, keys, pin, dispute, None)
    }
    pub fn open_signed(
        root: &Path,
        retained: &Path,
        series: Series,
        keys: [[u8; 32]; 2],
        pin: Option<(usize, u64)>,
        dispute: Option<[u8; 128]>,
        policy: Option<ReviewPolicy>,
    ) -> Result<Self> {
        if pin.is_none() && dispute.is_some() {
            return Err(Failure::Rollback);
        }
        let mut header = if policy.is_some() {
            b"R11G2".to_vec()
        } else {
            b"R11G1".to_vec()
        };
        header.extend(keys.into_iter().flatten());
        if let Some(p) = &policy {
            if keys.contains(&p.reviewer) || (p.decision.is_some() && dispute.is_none()) {
                return Err(Failure::Diverged);
            }
            header.extend(p.reviewer);
        }
        header.extend(series.header()?.bytes());
        let mut s = Self::load(root, retained, series, pin, Some(&header))?;
        s.guard = Some(review::Guard::open(
            root,
            retained,
            &header,
            pin.is_none(),
            s.totals,
            dispute,
            policy,
        )?);
        s.view()?;
        Ok(s)
    }

    pub fn suspended(&self) -> Result<bool> {
        self.view()?;
        Ok(self.guard.as_ref().is_some_and(review::Guard::stopped))
    }

    /// Preserve both economic journals. Any uncertain write poisons this handle.
    pub fn suspend(&mut self, id: [u8; 128]) -> Result<()> {
        if self.suspended()? {
            return Err(Failure::Suspended);
        }
        let guard = self.guard.as_mut().ok_or(Failure::Diverged)?;
        self.failed = true;
        guard.stop(self.totals, id)?;
        self.files.check(false)?;
        self.failed = false;
        Ok(())
    }

    /// Store one external decision claim. Never remove the stop.
    pub fn record_claim(&mut self, seal: [u8; 80]) -> Result<bool> {
        if !self.suspended()? {
            return Err(Failure::Diverged);
        }
        let g = self.guard.as_mut().ok_or(Failure::Diverged)?;
        self.failed = true;
        let added = g.decide(seal)?;
        self.files.check(false)?;
        self.failed = false;
        Ok(added)
    }

    fn load(
        root: &Path,
        retained: &Path,
        series: Series,
        pin: Option<(usize, u64)>,
        profile: Option<&[u8]>,
    ) -> Result<Self> {
        let plain = series.header()?;
        let files = Pair::open(
            root,
            retained,
            profile.unwrap_or(plain.as_bytes()),
            pin.is_none(),
        )?;
        let totals = Totals {
            through: series.first.window.after,
            ..Totals::default()
        };
        let mut book = Self {
            series,
            files,
            guard: None,
            totals,
            events: BTreeMap::new(),
            payments: BTreeSet::new(),
            cash: BTreeSet::new(),
            failed: false,
        };
        if let Some((minimum, now)) = pin {
            while let Some((claim, rows)) = book.files.next()? {
                let totals = book.plan(&rows)?;
                if disk::summary(rows.len(), totals) != claim {
                    return Err(Failure::Diverged);
                }
                book.apply(rows, totals);
            }
            if book.totals.count < minimum {
                return Err(Failure::Rollback);
            }
            if book.totals.through > now {
                return Err(Error::Period.into());
            }
        }
        book.files.check(true)?;
        Ok(book)
    }

    pub fn view(&self) -> Result<Totals> {
        if self.failed {
            return Err(Failure::Poisoned);
        }
        self.files.check(false)?;
        if let Some(g) = &self.guard {
            g.check()?;
        }
        Ok(self.totals)
    }
    pub fn event(&self, end: u64) -> Result<Option<&Movement>> {
        self.view()?;
        Ok(self.events.get(&end))
    }

    /// Return the number of new endpoints. Exact retries append nothing.
    pub fn ingest(
        &mut self,
        cut: &Cut,
        now: u64,
        p: &Statement<Payment>,
        m: &Statement<Movement>,
    ) -> Result<usize> {
        if self.suspended()? {
            return Err(Failure::Suspended);
        }
        let rows = self.additions(cut, now, p, m)?;
        let n = rows.len();
        if n == 0 {
            self.view()?;
            return Ok(0);
        }
        let totals = self.plan(&rows)?;
        self.failed = true;
        self.files.append(&rows, totals)?;
        self.apply(rows, totals);
        self.failed = false;
        Ok(n)
    }

    /// Recheck an alleged conflicting delivery without any append.
    pub fn verify_conflict(
        &self,
        cut: &Cut,
        now: u64,
        p: &Statement<Payment>,
        m: &Statement<Movement>,
    ) -> Result<()> {
        match self.additions(cut, now, p, m) {
            Err(Failure::Review(Error::Conflict)) => Ok(()),
            Err(e) => Err(e),
            Ok(_) => Err(Failure::Diverged),
        }
    }

    fn additions(
        &self,
        cut: &Cut,
        now: u64,
        p: &Statement<Payment>,
        m: &Statement<Movement>,
    ) -> Result<Vec<Movement>> {
        let current = self.view()?;
        let mut expected = self.series.first.clone();
        expected.window.after = cut.window.after;
        expected.window.through = cut.window.through;
        if cut != &expected {
            return Err(Error::Binding.into());
        }
        if now < current.through {
            return Err(Error::Period.into());
        }
        let report = reconcile(cut, now, p, m)?;
        let mut rows = Vec::new();
        for event in report.events {
            let row = event.movement;
            if row.payment.end <= current.through {
                if self.events.get(&row.payment.end) != Some(&row) {
                    return Err(Error::Conflict.into());
                }
            } else {
                rows.push(row)
            }
        }
        Ok(rows)
    }

    fn plan(&self, rows: &[Movement]) -> Result<Totals> {
        let mut t = self.totals;
        if rows.is_empty() || rows.len() > MAX_FUNDING_EVENTS || rows.len() > LIMIT - t.count {
            return Err(Error::Capacity.into());
        }
        let mut payments = BTreeSet::new();
        let mut cash = BTreeSet::new();
        let w = &self.series.first.window;
        for r in rows {
            let p = &r.payment;
            if p.start != t.through || t.through.checked_add(w.interval) != Some(p.end) {
                return Err(Error::Period.into());
            }
            if !valid(&p.id)
                || !valid(&r.id)
                || self.payments.contains(&p.id)
                || self.cash.contains(&r.id)
                || !payments.insert(&p.id)
                || !cash.insert(&r.id)
            {
                return Err(Error::Identity.into());
            }
            let side = if p.usd_atoms < 0 {
                &mut t.debit
            } else {
                &mut t.credit
            };
            *side = side
                .checked_add(p.usd_atoms.unsigned_abs())
                .ok_or(Error::Overflow)?;
            t.through = p.end;
        }
        if t.count == 0 && t.through != w.through {
            return Err(Error::Period.into());
        }
        t.count += rows.len();
        t.net = difference(t.credit, t.debit)?;
        Ok(t)
    }
    fn apply(&mut self, rows: Vec<Movement>, t: Totals) {
        for r in rows {
            self.payments.insert(r.payment.id.clone());
            self.cash.insert(r.id.clone());
            self.events.insert(r.payment.end, r);
        }
        self.totals = t;
    }
}

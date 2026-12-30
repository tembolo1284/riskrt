//! Compare two normalized paper records for one USD linear perpetual.
//! Amounts are signed USD atoms. Only explicit settled rows are admissible.
//! The caller authenticates both sources and retains the independent cut.
use crate::{
    LedgerEnvironment, LedgerScope, LinearContractKind, LinearContractSpec, USD_SCALE,
    basis::carry::MAX_FUNDING_EVENTS,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub scope: LedgerScope,
    pub contract: LinearContractSpec,
    /// Unix seconds. Cover each interval in (after, through].
    pub after: u64,
    pub through: u64,
    pub interval: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub window: Window,
    pub funding_source: u64,
    pub cash_source: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Forecast,
    Pending,
    Settled,
    Reversed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement<T> {
    pub window: Window,
    pub state: State,
    pub source: u64,
    pub currency: String,
    pub scale: u32,
    /// Gross totals over unique records.
    pub debit: u128,
    pub credit: u128,
    pub rows: Vec<T>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payment {
    pub id: String,
    pub start: u64,
    pub end: u64,
    /// Positive receives, negative pays. Zero requires an explicit record.
    pub usd_atoms: i128,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Movement {
    pub id: String,
    /// The independently reported funding reference, period and economics.
    pub payment: Payment,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub key: String,
    pub movement: Movement,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    events: Vec<Event>,
    debit: u128,
    credit: u128,
    net: i128,
    checkpoint: String,
}
impl Review {
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    pub fn debit(&self) -> u128 {
        self.debit
    }
    pub fn credit(&self) -> u128 {
        self.credit
    }
    pub fn net(&self) -> i128 {
        self.net
    }
    /// Retain the entire canonical record independently of the inputs.
    pub fn checkpoint(&self) -> &str {
        &self.checkpoint
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Binding,
    Period,
    Capacity,
    Conflict,
    Coverage,
    Identity,
    Mismatch,
    Totals,
    Overflow,
    Checkpoint,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "funding review: {self:?}")
    }
}
impl std::error::Error for Error {}

fn valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_graphic())
}
fn check<T>(s: &Statement<T>, w: &Window, source: u64) -> Result<(), Error> {
    if s.state != State::Settled
        || s.source != source
        || s.window != *w
        || s.currency != "USD"
        || s.scale != USD_SCALE
    {
        return Err(Error::Binding);
    }
    if s.rows.len() > 2 * MAX_FUNDING_EVENTS {
        return Err(Error::Capacity);
    }
    Ok(())
}
fn index<T: Eq>(rows: &[T], end: impl Fn(&T) -> u64) -> Result<BTreeMap<u64, &T>, Error> {
    let mut map = BTreeMap::new();
    for row in rows {
        if map.insert(end(row), row).is_some_and(|old| old != row) {
            return Err(Error::Conflict);
        }
    }
    Ok(map)
}
pub(crate) fn difference(credit: u128, debit: u128) -> Result<i128, Error> {
    let mag = credit.abs_diff(debit);
    if credit < debit && mag == i128::MIN.unsigned_abs() {
        return Ok(i128::MIN);
    }
    let n = i128::try_from(mag).map_err(|_| Error::Overflow)?;
    Ok(if credit < debit { -n } else { n })
}

/// Rebuild a complete report. Never update spendable cash or collateral.
pub fn reconcile(
    cut: &Cut,
    now: u64,
    payments: &Statement<Payment>,
    cash: &Statement<Movement>,
) -> Result<Review, Error> {
    let w = &cut.window;
    let s = &w.scope;
    let c = &w.contract;
    if s.environment != LedgerEnvironment::Paper
        || !s.is_valid()
        || c.validate().is_err()
        || c.kind != LinearContractKind::Perpetual
        || c.instrument_id.venue != s.venue
        || cut.funding_source == 0
        || cut.cash_source == 0
        || cut.funding_source == cut.cash_source
    {
        return Err(Error::Binding);
    }
    check(payments, w, cut.funding_source)?;
    check(cash, w, cut.cash_source)?;
    if w.after == 0
        || w.after >= w.through
        || w.through > now
        || w.interval == 0
        || !(w.through - w.after).is_multiple_of(w.interval)
    {
        return Err(Error::Period);
    }
    let count = (w.through - w.after) / w.interval;
    if count > MAX_FUNDING_EVENTS as u64 {
        return Err(Error::Capacity);
    }
    let p = index(&payments.rows, |x| x.end)?;
    let m = index(&cash.rows, |x| x.payment.end)?;
    if p.len() != count as usize || m.len() != p.len() {
        return Err(Error::Coverage);
    }
    let mut ids = BTreeSet::new();
    let mut refs = BTreeSet::new();
    let mut events = Vec::with_capacity(p.len());
    let (mut debit, mut credit) = (0u128, 0u128);
    let mut start = w.after;
    let u = c.units;
    // All variable identifiers are printable ASCII without whitespace.
    let mut checkpoint = format!(
        "R11F1 paper USD {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
        USD_SCALE,
        s.venue,
        s.account_id,
        s.portfolio_id,
        c.instrument_id.product_id,
        c.asset.product(),
        u.quantity_atoms,
        u.quantity_scale,
        u.price_atoms,
        u.price_scale,
        w.after,
        w.through,
        w.interval,
        cut.funding_source,
        cut.cash_source,
        count
    );
    for (end, row) in p {
        if row.start != start || start.checked_add(w.interval) != Some(end) {
            return Err(Error::Period);
        }
        let mov = *m.get(&end).ok_or(Error::Coverage)?;
        if &mov.payment != row {
            return Err(Error::Mismatch);
        }
        if !valid(&row.id) || !valid(&mov.id) || !ids.insert(&row.id) || !refs.insert(&mov.id) {
            return Err(Error::Identity);
        }
        let sum = if row.usd_atoms < 0 {
            &mut debit
        } else {
            &mut credit
        };
        *sum = sum
            .checked_add(row.usd_atoms.unsigned_abs())
            .ok_or(Error::Overflow)?;
        let key = format!(
            "funding-v1 paper {} {} {} {} {}",
            s.venue, s.account_id, s.portfolio_id, c.instrument_id.product_id, end
        );
        checkpoint.push_str(&format!(
            "{key} {start} {} {} {}\n",
            row.id, mov.id, row.usd_atoms
        ));
        events.push(Event {
            key,
            movement: mov.clone(),
        });
        start = end;
    }
    if start != w.through {
        return Err(Error::Coverage);
    }
    if (payments.debit, payments.credit) != (debit, credit)
        || (cash.debit, cash.credit) != (debit, credit)
    {
        return Err(Error::Totals);
    }
    let net = difference(credit, debit)?;
    checkpoint.push_str(&format!("totals {debit} {credit} {net}\n"));
    Ok(Review {
        events,
        debit,
        credit,
        net,
        checkpoint,
    })
}

/// Replay the entire window against a separately retained exact checkpoint.
pub fn recover(
    cut: &Cut,
    now: u64,
    payments: &Statement<Payment>,
    cash: &Statement<Movement>,
    expected: &str,
) -> Result<Review, Error> {
    let r = reconcile(cut, now, payments, cash)?;
    if r.checkpoint() != expected {
        return Err(Error::Checkpoint);
    }
    Ok(r)
}

#[cfg(unix)]
pub mod durable;

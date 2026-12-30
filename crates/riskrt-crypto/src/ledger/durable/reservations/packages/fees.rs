//! Read-only fee reconciliation for terminal paper orders.
mod paired;
pub mod registry;
use super::super::codec::{asset, put, text};
use super::{Config, Issuer, LegEnd, MAX_FILLS_PER_LEG, PairFill, Role, hedge::SEC};
use crate::{
    LedgerEnvironment, LedgerScope, LinearContractSpec, USD_SCALE,
    funding::{State, difference},
    ledger::exact_quote_atoms,
};
pub use paired::{Combined, Market, OrderCut};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub scope: LedgerScope,
    pub contract: LinearContractSpec,
    pub approval_id: (u128, u64),
    pub sequence: u64,
    pub signed_contracts: i64,
    pub end: LegEnd,
}
#[derive(Clone, Debug)]
pub struct Statement<T, C = Cut> {
    pub cut: C,
    pub source: u64,
    pub currency: String,
    pub scale: u32,
    pub state: State,
    pub debit: u128,
    pub credit: u128,
    pub rows: Vec<T>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fee {
    pub id: u128,
    pub fill: PairFill,
    /// USD scale 18. Negative pays, positive receives.
    pub atoms: i128,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cash {
    pub id: u128,
    pub fee_id: u128,
    pub match_id: u64,
    pub atoms: i128,
}
#[derive(Clone, Copy)]
pub struct Evidence<'a, C = Cut> {
    /// Independent expected sources in fee, cash order.
    pub sources: [u64; 2],
    pub fees: &'a Statement<Fee, C>,
    pub cash: &'a Statement<Cash, C>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub notional: u128,
    pub debit: u128,
    pub credit: u128,
    pub net: i128,
    rows: Vec<(Fee, Cash)>,
    pin: Vec<u8>,
}
impl Report {
    pub fn rows(&self) -> &[(Fee, Cash)] {
        &self.rows
    }
    pub fn checkpoint(&self) -> &[u8] {
        &self.pin
    }
}
#[derive(Debug)]
pub enum Error {
    Journal(super::Error),
    NotFinal,
    Binding,
    Capacity,
    Conflict,
    Coverage,
    Identity,
    Mismatch,
    Totals,
    Overflow,
    Checkpoint,
}
impl From<super::Error> for Error {
    fn from(e: super::Error) -> Self {
        Self::Journal(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "linear fee review: {self:?}")
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;

fn index<T: Eq, C>(
    s: &Statement<T, C>,
    source: u64,
    key: impl Fn(&T) -> u64,
) -> Result<BTreeMap<u64, &T>> {
    if s.source != source
        || s.currency != "USD"
        || s.scale != USD_SCALE
        || s.state != State::Settled
    {
        return Err(Error::Binding);
    }
    if s.rows.len() > 2 * MAX_FILLS_PER_LEG {
        return Err(Error::Capacity);
    }
    let mut m = BTreeMap::new();
    for row in &s.rows {
        if m.insert(key(row), row).is_some_and(|old| old != row) {
            return Err(Error::Conflict);
        }
    }
    Ok(m)
}

fn header(c: &Cut, [fs, cs]: [u64; 2], count: usize) -> Vec<u8> {
    let u = c.contract.units;
    let mut pin = b"R11L1 paper USD18".to_vec();
    for name in [
        &c.scope.venue,
        &c.scope.account_id,
        &c.scope.portfolio_id,
        &c.contract.instrument_id.product_id,
    ] {
        text(&mut pin, name)
    }
    let e = c.end;
    put!(
        pin,
        asset(c.contract.asset),
        c.contract.kind.expires_at().unwrap_or(0),
        u.quantity_atoms,
        u.quantity_scale,
        u.price_atoms,
        u.price_scale,
        c.approval_id.0,
        c.approval_id.1,
        c.sequence,
        c.signed_contracts,
        e.kind as u8,
        e.use_sequence,
        e.order_id,
        e.cancelled,
        e.at_ns
    );
    pin.extend(e.digest);
    put!(pin, fs, cs, count as u64);
    pin
}

impl Issuer {
    /// Caller authenticates the two statements separately. Time in Unix seconds.
    pub fn linear_fees(&self, now: u64, x: Evidence<'_>) -> Result<Report> {
        let s = self.current(now)?;
        let t = s.closed.as_ref().ok_or(Error::NotFinal)?;
        let fills = self.recorded_fills(Role::Linear, now)?;
        if t.unresolved_hedge.is_some()
            || fills.is_empty()
            || s.progress.sequence != t.exposure.sequence
        {
            return Err(Error::NotFinal);
        }
        let p = &t.balances.event.package;
        let c = &x.fees.cut;
        let [fs, cs] = x.sources;
        if fs == 0
            || cs == 0
            || fs == cs
            || c != &x.cash.cut
            || c.scope.environment != LedgerEnvironment::Paper
            || c.scope != p.scope
            || c.approval_id != t.exposure.approval_id
            || c.sequence != t.exposure.sequence
            || c.signed_contracts != p.change.contracts_delta
            || c.end != t.ends[1]
            || s.config
                .opening
                .universe
                .linear
                .get(&p.change.instrument_id)
                != Some(&c.contract)
        {
            return Err(Error::Binding);
        }
        let r = price(
            &x,
            fills,
            c.contract.units,
            c.contract.kind.expires_at(),
            t.exposure.linear.quote_atoms,
            header(c, x.sources, fills.len()),
        )?;
        self.current(now)?;
        Ok(r)
    }
}
fn price<C>(
    x: &Evidence<'_, C>,
    fills: &[PairFill],
    u: crate::Units,
    expiry: Option<u64>,
    quote: u128,
    mut pin: Vec<u8>,
) -> Result<Report> {
    let [fs, cs] = x.sources;
    let fees = index(x.fees, fs, |f| f.fill.match_id)?;
    let cash = index(x.cash, cs, |m| m.match_id)?;
    if fees.len() != fills.len() || cash.len() != fills.len() {
        return Err(Error::Coverage);
    }
    let (mut ids, mut refs) = (BTreeSet::new(), BTreeSet::new());
    let mut rows = Vec::with_capacity(fills.len());
    let (mut notional, mut debit, mut credit) = (0u128, 0u128, 0u128);
    for &f in fills {
        let k = &f.match_id;
        let (Some(&&a), Some(&&b)) = (fees.get(k), cash.get(k)) else {
            return Err(Error::Coverage);
        };
        if a.id == 0 || b.id == 0 || !ids.insert(a.id) || !refs.insert(b.id) {
            return Err(Error::Identity);
        }
        if a.fill != f
            || b.fee_id != a.id
            || b.atoms != a.atoms
            || expiry.is_some_and(|v| f.timestamp_ns / SEC >= v)
        {
            return Err(Error::Mismatch);
        }
        let q = exact_quote_atoms(f.qty, f.ticks, u).map_err(|_| Error::Overflow)?;
        notional = notional.checked_add(q).ok_or(Error::Overflow)?;
        let side = if a.atoms < 0 { &mut debit } else { &mut credit };
        *side = side
            .checked_add(a.atoms.unsigned_abs())
            .ok_or(Error::Overflow)?;
        put!(
            pin,
            f.order_id,
            f.match_id,
            f.qty,
            f.ticks,
            f.leaves,
            f.timestamp_ns,
            u8::from(f.taker),
            q,
            a.id,
            b.id,
            a.atoms
        );
        rows.push((a, b));
    }
    if notional != quote
        || [(x.fees.debit, x.fees.credit), (x.cash.debit, x.cash.credit)] != [(debit, credit); 2]
    {
        return Err(Error::Totals);
    }
    let net = difference(credit, debit).map_err(|_| Error::Overflow)?;
    put!(pin, notional, debit, credit, net);
    Ok(Report {
        notional,
        debit,
        credit,
        net,
        rows,
        pin,
    })
}
impl Config {
    /// Rebuild from all three package journals in read-only mode.
    pub fn replay_linear_fees(
        &self,
        path: &Path,
        now: u64,
        x: Evidence<'_>,
        pin: &[u8],
    ) -> Result<Report> {
        let r = self
            .load(path, x.fees.cut.sequence, false, false)?
            .linear_fees(now, x)?;
        if r.checkpoint() != pin {
            return Err(Error::Checkpoint);
        }
        Ok(r)
    }
}

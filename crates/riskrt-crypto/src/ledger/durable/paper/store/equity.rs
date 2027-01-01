//! Fixed capital, one paper BTC buy. Every report is historical.
use super::{PaperCoordinator, portfolio::Cut};
use crate::{
    Asset, LedgerEnvironment, LedgerScope, Side, Units, exact_quote_atoms,
    ledger::durable::reservations::{
        Error as Disk,
        stream::{self, Stream},
    },
};
use Error::*;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Storage(Disk),
    Binding,
    Ledger,
    Clock,
    Depth,
    Bridge,
    Order,
    Overflow,
    Zero,
    Replay,
    Poisoned,
}
impl From<Disk> for Error {
    fn from(e: Disk) -> Self {
        Storage(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "paper equity: {self:?}")
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;
const U: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

#[derive(Clone, Debug)]
pub struct Policy {
    pub scope: LedgerScope,
    pub history: u128,
    pub version: u64,
    pub sources: [u64; 2],
    pub session: u64,
    pub opening: u128,
    pub max_age_ns: u64,
    pub exit_bps: u16,
}
/// Independent complete wallet. USD18 totals include holds and already reflect fees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallet {
    pub cut: Cut,
    pub number: u64,
    pub observed_ns: u64,
    pub complete: bool,
    pub cash: u128,
    pub held: u128,
    pub btc_e8: u64,
    pub fees: u128,
}
/// Normalized BTC-USD quote from a trusted adapter at the evaluation instant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bid {
    pub session: u64,
    pub publication: u64,
    pub sequence: u64,
    pub received: u64,
    pub exchange: u64,
    pub book: u64,
    pub now: u64,
    pub until: u64,
    pub cents: u64,
    pub size_e8: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    w: Wallet,
    q: Bid,
    order: String,
    fill: String,
    principal: u128,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub ladder: ladder::View,
    number: u64,
    gross: u128,
    exit_cost: u128,
    equity: u128,
    high: u128,
}
impl Report {
    pub fn number(&self) -> u64 {
        self.number
    }
    pub fn equity(&self) -> u128 {
        self.equity
    }
    pub fn high(&self) -> u128 {
        self.high
    }
    pub fn proceeds(&self) -> (u128, u128) {
        (self.gross, self.exit_cost)
    }
    /// Unrounded loss fraction, numerator and denominator in USD18.
    pub fn drawdown(&self) -> (u128, u128) {
        (self.high - self.equity, self.high)
    }
}

impl PaperCoordinator {
    /// Match the independent wallet and bid to this exact paper cut.
    pub fn equity_sample(&self, w: Wallet, q: Bid) -> Result<Sample> {
        let status = self.status().map_err(|_| Ledger)?;
        let v = status.ledger;
        let c = &w.cut;
        let b = v.asset(Asset::Btc).ok_or(Ledger)?;
        let l = &self.state.ledger;
        if status.halt_reason.is_some()
            || v.reconciliation_required
            || !w.complete
            || v.scope != c.scope
            || c.policy != status.policy_version
            || c.ledger != v.version
            || c.journal != status.last_sequence
            || c.market != q.publication
            || v.assets.len() != 1
            || b.units != U
            || b.held_atoms != 0
            || l.orders.len() > 1
            || l.fills.len() > 1
            || w.cash != v.cash_usd_atoms
            || w.held != v.held_usd_atoms
            || u128::from(w.btc_e8) != b.position_atoms
        {
            return Err(Ledger);
        }
        if w.observed_ns == 0 || w.observed_ns.min(q.book) / 1_000_000_000 < status.last_event_at {
            return Err(Clock);
        }
        let mut order = String::new();
        if let Some(x) = l.orders.values().next() {
            if x.order.side != Side::Buy {
                return Err(Ledger);
            }
            order = x.order.client_order_id.clone()
        }
        let (fill, principal) = if let Some((x, _)) = l.fills.values().next() {
            if x.lots != w.btc_e8 || x.fee_usd_atoms != w.fees || x.client_order_id != order {
                return Err(Bridge);
            }
            (x.execution_id.clone(), x.quote_usd_atoms)
        } else {
            if w.btc_e8 != 0 || w.fees != 0 {
                return Err(Bridge);
            }
            (String::new(), 0)
        };
        Ok(Sample {
            w,
            q,
            order,
            fill,
            principal,
        })
    }
}

impl Policy {
    fn header(&self) -> Result<Vec<u8>> {
        let s = &self.scope;
        let [a, m] = self.sources;
        if !s.is_valid()
            || s.environment != LedgerEnvironment::Paper
            || self.history == 0
            || self.version == 0
            || a == 0
            || m == 0
            || a == m
            || self.session == 0
            || self.opening == 0
            || self.max_age_ns == 0
            || self.exit_bps > 10000
        {
            return Err(Binding);
        }
        Ok(format!(
            "BTC-USD {} {} {} {} {} {a} {m} {} {} {} {}",
            s.venue,
            s.account_id,
            s.portfolio_id,
            self.history,
            self.version,
            self.session,
            self.opening,
            self.max_age_ns,
            self.exit_bps
        )
        .into_bytes())
    }
}

pub struct History {
    risk_files: [std::path::PathBuf; 2],
    p: Policy,
    files: [Stream; 2],
    last: Option<(Sample, Report)>,
    poison: bool,
}
impl History {
    pub fn create(a: &Path, b: &Path, p: Policy) -> Result<Self> {
        Self::open(a, b, p, None)
    }
    /// Recompute from the independently retained, complete input sequence.
    pub fn recover(a: &Path, b: &Path, p: Policy, archive: &[Sample]) -> Result<Self> {
        Self::open(a, b, p, Some(archive))
    }
    fn open(a: &Path, b: &Path, p: Policy, archive: Option<&[Sample]>) -> Result<Self> {
        let header = p.header()?;
        let new = archive.is_none();
        let a = stream::target(a, new)?;
        let b = stream::target(b, new)?;
        if a.starts_with(&b) || b.starts_with(&a) {
            return Err(Binding);
        }
        if new {
            stream::initialize(&a)?;
            stream::initialize(&b)?
        }
        let files = [
            Stream::open(a.join("equity.bin"), b"R12EQ001", &header, new, true)?,
            Stream::open(b.join("equity.bin"), b"R12EK001", &header, new, true)?,
        ];
        let mut h = Self {
            risk_files: [a.join("capacity.bin"), b.join("capacity.bin")],
            p,
            files,
            last: None,
            poison: false,
        };
        if let Some(rows) = archive {
            for x in rows {
                let (r, bytes) = h.calculate(x)?;
                for f in &mut h.files {
                    if f.read(b'E')?.as_ref() != Some(&bytes) {
                        return Err(Replay);
                    }
                }
                h.last = Some((x.clone(), r))
            }
            for f in &mut h.files {
                if f.read(b'E')?.is_some() {
                    return Err(Replay);
                }
            }
        }
        h.check(true)?;
        Ok(h)
    }
    fn check(&self, sync: bool) -> Result<()> {
        if self.poison {
            return Err(Poisoned);
        }
        for f in &self.files {
            f.check(sync)?
        }
        Ok(())
    }
    pub fn last(&self) -> Result<Option<Report>> {
        self.check(false)?;
        Ok(self.last.as_ref().map(|(_, r)| *r))
    }
    /// Exact retry of the latest observation returns false without appending.
    pub fn record(&mut self, x: &Sample) -> Result<bool> {
        self.check(false)?;
        if self.last.as_ref().is_some_and(|(y, _)| x == y) {
            return Ok(false);
        }
        let (r, bytes) = self.calculate(x)?;
        self.poison = true;
        for f in &mut self.files {
            f.append(b'E', &bytes)?
        }
        for f in &self.files {
            f.check(false)?
        }
        self.last = Some((x.clone(), r));
        self.poison = false;
        Ok(true)
    }
    fn calculate(&self, x: &Sample) -> Result<(Report, Vec<u8>)> {
        Self::evaluate(&self.p, self.last.as_ref().map(|(y, r)| (y, r)), x)
    }
    fn evaluate(
        p: &Policy,
        previous: Option<(&Sample, &Report)>,
        x: &Sample,
    ) -> Result<(Report, Vec<u8>)> {
        let Sample {
            w,
            q,
            order,
            fill,
            principal,
        } = x;
        let c = &w.cut;
        if p.scope != c.scope
            || c.policy != p.version
            || [c.account_source, c.mark_source] != p.sources
            || p.session != q.session
            || q.publication == 0
            || q.sequence == 0
        {
            return Err(Binding);
        }
        if q.now >= q.until
            || q.book == 0
            || q.book > q.received
            || q.received > q.now
            || q.exchange == 0
            || q.exchange > q.now
            || q.until - q.book > 3_000_000_000
            || [w.observed_ns, q.book, q.exchange]
                .iter()
                .any(|&t| q.now.checked_sub(t).is_none_or(|d| d > p.max_age_ns))
        {
            return Err(Clock);
        }
        if q.cents == 0 || q.size_e8 == 0 || q.size_e8 < w.btc_e8 {
            return Err(Depth);
        }
        if w.cash
            .checked_add(*principal)
            .and_then(|v| v.checked_add(w.fees))
            != Some(p.opening)
        {
            return Err(Bridge);
        }
        let mut high = p.opening;
        if let Some((y, r)) = previous {
            let old = &y.w;
            if r.number.checked_add(1) != Some(w.number)
                || q.now <= y.q.now
                || q.publication <= y.q.publication
                || q.sequence <= y.q.sequence
                || q.book < y.q.book
                || q.received < y.q.received
                || w.observed_ns < old.observed_ns
                || c.ledger < old.cut.ledger
                || c.journal < old.cut.journal
                || (!y.order.is_empty() && order != &y.order)
                || (!y.fill.is_empty()
                    && (fill != &y.fill
                        || principal != &y.principal
                        || w.fees != old.fees
                        || w.btc_e8 != old.btc_e8))
                || (c.ledger == old.cut.ledger
                    && (w.cash, w.held, w.btc_e8, order, fill)
                        != (old.cash, old.held, old.btc_e8, &y.order, &y.fill))
                || (c.ledger > old.cut.ledger && c.journal == old.cut.journal)
            {
                return Err(Order);
            }
            high = r.high
        } else if w.number != 1
            || c.ledger != 1
            || c.journal != 1
            || !order.is_empty()
            || w.cash != p.opening
        {
            return Err(Order);
        }
        let gross = exact_quote_atoms(w.btc_e8, q.cents, U).map_err(|_| Overflow)?;
        // E8 lots times cents in USD18 are always divisible by 10,000.
        let exit_cost = gross / 10000 * u128::from(p.exit_bps);
        let equity = w.cash.checked_add(gross - exit_cost).ok_or(Overflow)?;
        if equity == 0 {
            return Err(Zero);
        }
        let report = Report {
            ladder: ladder::step(previous.map(|(_, r)| r.ladder), q.now, equity),
            number: w.number,
            gross,
            exit_cost,
            equity,
            high: high.max(equity),
        };
        let mut bytes = Vec::new();
        macro_rules! put {
            ($($n:expr),*) => { $(bytes.extend_from_slice(&$n.to_le_bytes());)* };
        }
        put!(
            w.number,
            c.ledger,
            c.journal,
            w.observed_ns,
            w.cash,
            w.held,
            w.btc_e8,
            w.fees,
            principal,
            q.publication,
            q.sequence,
            q.received,
            q.exchange,
            q.book,
            q.now,
            q.until,
            q.cents,
            q.size_e8,
            gross,
            exit_cost,
            equity,
            report.high
        );
        for id in [order, fill] {
            bytes.push(id.len() as u8);
            bytes.extend_from_slice(id.as_bytes())
        }
        Ok((report, bytes))
    }
}

pub mod sizing;

pub mod capacity;

pub mod ladder;

pub mod recovery;

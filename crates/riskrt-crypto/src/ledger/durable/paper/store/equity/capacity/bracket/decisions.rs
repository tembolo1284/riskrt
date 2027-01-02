//! Durable observations at one historical cut. No order authority.
use super::super::{Disk, Stream, wire};
use super::{
    Asset, Block, Book, Checks, Hold, PaperCoordinator, Plan, Report, Sample, ladder::Reason,
};
use crate::{Reject, ledger::durable::paper::codec};
use std::collections::BTreeMap;

#[derive(Debug)]
pub enum Error {
    Storage(Disk),
    Review(Hold),
    Binding,
    Replay,
    Poisoned,
    Full,
    Frozen,
}
impl From<Disk> for Error {
    fn from(e: Disk) -> Self {
        Self::Storage(e)
    }
}
type Result<T> = std::result::Result<T, Error>;

/// Rebuild from trusted historical inputs on every call.
pub struct Observation<'a> {
    pub sample: Sample,
    /// Best ask in cents and depth in E8 lots.
    pub ask: (u64, u64),
    /// Monotonic evaluation time, clock error and book age in nanoseconds.
    pub mono: u64,
    pub error: u64,
    pub age: u64,
    pub checks: Checks<'a>,
}
impl Observation<'_> {
    fn terms(&self) -> [u64; 6] {
        [
            self.ask.0,
            self.ask.1,
            self.mono,
            self.error,
            self.age,
            self.checks.slip_cents,
        ]
    }
}

/// Only a new, non-conflicting decision returns its historical report.
#[derive(Debug)]
pub enum Update {
    Recorded(u64, Box<Report>),
    Retry(u64),
    Conflict(u64),
}

pub struct Log<'a, 'h> {
    b: &'a Book<'h>,
    p: &'a PaperCoordinator,
    files: [Stream; 2],
    terms: [u64; 6],
    ids: BTreeMap<u128, usize>,
    rows: Vec<Plan>,
    poison: bool,
    frozen: bool,
}
macro_rules! put{
($b:ident,$($v:expr),+)=>{$($b.extend_from_slice(&($v).to_le_bytes());)+};
}
impl<'a, 'h> Log<'a, 'h> {
    pub fn create(b: &'a Book<'h>, p: &'a PaperCoordinator, o: &Observation<'_>) -> Result<Self> {
        Self::start(b, p, o, None)
    }
    /// Supply every appended proposal in order, including any final conflict.
    pub fn recover(
        b: &'a Book<'h>,
        p: &'a PaperCoordinator,
        o: &Observation<'_>,
        archive: &[Plan],
    ) -> Result<Self> {
        Self::start(b, p, o, Some(archive))
    }
    fn start(
        b: &'a Book<'h>,
        p: &'a PaperCoordinator,
        o: &Observation<'_>,
        archive: Option<&[Plan]>,
    ) -> Result<Self> {
        use Error::*;
        b.state().map_err(|e| Review(Hold::Book(e)))?;
        let h = &b.h;
        let s = &h.last.as_ref().ok_or(Binding)?.0;
        if *s != o.sample
            || s.w.cut.mark_source != 9
            || o.ask.0 <= s.q.cents
            || o.ask.1 == 0
            || o.checks.slip_cents == 0
            || p.equity_sample(s.w.clone(), s.q.clone())
                .map_err(|_| Binding)?
                != *s
        {
            return Err(Binding);
        }
        let mut header = codec::policy_bytes(&p.state.policy).map_err(|_| Binding)?;
        let anchor = wire::header(h, b.limits).map_err(|_| Binding)?;
        put!(header, anchor.len() as u64);
        header.extend(anchor);
        let terms = o.terms();
        for t in terms {
            put!(header, t);
        }
        put!(header, b.rows.len() as u64);
        for row in &b.rows {
            header.extend(wire::event(*row));
        }
        let [a, c] = h
            .risk_files
            .each_ref()
            .map(|v| v.with_file_name("decisions.bin"));
        let new = archive.is_none();
        let files = [
            Stream::open(a, b"R12DP001", &header, new, true)?,
            Stream::open(c, b"R12DK001", &header, new, true)?,
        ];
        let mut log = Self {
            b,
            p,
            files,
            terms,
            ids: BTreeMap::new(),
            rows: Vec::new(),
            poison: false,
            frozen: false,
        };
        if let Some(rows) = archive {
            for x in rows {
                log.process(o, x, true)?;
            }
            for f in &mut log.files {
                if f.read(b'D')?.is_some() {
                    return Err(Replay);
                }
                f.check(true)?;
            }
        }
        log.status()?;
        Ok(log)
    }
    /// Number of durable rows and whether an ID collision froze the log.
    pub fn status(&self) -> Result<(usize, bool)> {
        if self.poison {
            return Err(Error::Poisoned);
        }
        self.b
            .check(false)
            .map_err(|e| Error::Review(Hold::Book(e)))?;
        for f in &self.files {
            f.check(false)?
        }
        Ok((self.rows.len(), self.frozen))
    }
    pub fn record(&mut self, o: &Observation<'_>, x: &Plan) -> Result<Update> {
        self.status()?;
        self.process(o, x, false)
    }
    fn process(&mut self, o: &Observation<'_>, x: &Plan, replay: bool) -> Result<Update> {
        use Error::*;
        if self.frozen {
            return Err(Frozen);
        }
        if self.terms != o.terms() {
            return Err(Binding);
        }
        let r = self
            .b
            .review_bracket(self.p, &o.sample, o.ask, o.checks, x)
            .map_err(Review)?;
        if let Some(&i) = self.ids.get(&x.id).filter(|&&i| self.rows[i] == *x) {
            return if replay {
                Err(Replay)
            } else {
                Ok(Update::Retry(i as u64 + 1))
            };
        }
        let i = self.rows.len();
        if i >= 4096 {
            return Err(Full);
        }
        let n = i as u64 + 1;
        let ids = [x.id, x.entry, x.stop.id, x.target.id];
        let conflict = ids.iter().any(|k| self.ids.contains_key(k));
        let data = encode(n, &r, conflict)?;
        // Any uncertain append disables this handle, including on the second copy.
        self.poison = true;
        for f in &mut self.files {
            if replay {
                if f.read(b'D')?.as_ref() != Some(&data) {
                    return Err(Replay);
                }
            } else {
                f.append(b'D', &data)?
            }
        }
        if !replay {
            for f in &self.files {
                f.check(false)?
            }
        }
        self.rows.push(x.clone());
        self.frozen = conflict;
        for k in ids {
            self.ids.entry(k).or_insert(i);
        }
        self.poison = false;
        Ok(if conflict {
            Update::Conflict(n)
        } else {
            Update::Recorded(n, Box::new(r))
        })
    }
}

// Remaining plan fields are fixed by the anchor, checked links and terms.
fn encode(n: u64, r: &Report, conflict: bool) -> Result<Vec<u8>> {
    let x = &r.plan;
    let a = &r.risk;
    let mut b = Vec::new();
    put!(
        b,
        n,
        u8::from(conflict),
        u8::from(r.fits()),
        x.id,
        x.entry,
        x.stop.id,
        x.target.id,
        x.lots,
        x.limit_cents,
        x.stop.cents,
        x.target.cents,
        x.expires_ns,
        r.stop_loss,
        r.target_net,
        r.impact.required_atoms,
        r.impact.fee_atoms,
        r.impact.expires,
        a.estimate.budget,
        a.aggregate_left
    );
    for v in [a.day_left, a.week_left, r.max_lots.map(u128::from)] {
        put!(b, u8::from(v.is_some()), v.unwrap_or_default());
    }
    // Disjoint stable ranges for ladder, bracket and portfolio reasons.
    for reason in &a.reasons {
        use Reason::*;
        b.push(match reason {
            Drawdown => 1,
            MissingDay => 2,
            MissingWeek => 3,
            DayHalt => 4,
            WeekHalt => 5,
            DayRoom => 6,
            WeekRoom => 7,
            Trade => 8,
            Cash => 9,
            Aggregate => 10,
            Occupied => 11,
            Conflict => 12,
            ProtectionGap => 13,
            MissingMark => 14,
        })
    }
    for block in &r.blocks {
        use Block::*;
        b.push(match block {
            BidDepth => 21,
            AskDepth => 22,
            TargetCap => 23,
            Trade => 24,
            Aggregate => 25,
            Day => 26,
            Week => 27,
        })
    }
    for restriction in &r.impact.restrictions {
        use Reject::*;
        b.push(match restriction {
            Disabled => 31,
            UnreconciledOrBusy => 32,
            QuantityLimit => 33,
            PriceCollar => 34,
            OrderNotionalLimit => 35,
            InsufficientUsd => 36,
            PositionLimit(Asset::Btc) => 37,
            GrossPositionLimit => 38,
            _ => return Err(Error::Binding),
        })
    }
    Ok(b)
}

//! Paired historical review journals. No position, order or limit mutation.
use super::{
    Error, History, Path, Policy, Report, Result, Sample, Stream,
    ladder::{self, Tier, View},
    stream,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
pub struct Trial {
    pub below_bp: u16,
    pub dwell_ns: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub version: u64,
    pub trial: Option<Trial>,
}

/// Independent paper evidence. Lots are E8. Risk is USD18.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cover {
    pub at_ns: u64,
    pub fill: String,
    pub reconciled: bool,
    pub pending: u64,
    pub stop: u64,
    pub target: u64,
    pub open: u128,
    pub additional: u128,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u128,
    pub evidence: u128,
    pub history: u128,
    pub version: u64,
    pub number: u64,
    pub at_ns: u64,
    pub from: Tier,
    pub to: Tier,
    pub reason: u16,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub sample: Sample,
    pub cover: Option<Cover>,
    pub request: Option<Request>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Outcome {
    Observed = 0,
    Disabled = 1,
    Reused = 2,
    Binding = 3,
    Blocked = 4,
    Waiting = 5,
    Applied = 6,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub report: Report,
    pub prior: Tier,
    pub effective: Tier,
    pub since: Option<u64>,
    pub outcome: Outcome,
}
use Tier::*;

fn code(t: Tier) -> u8 {
    match t {
        Normal => 0,
        Caution => 1,
        Defensive => 2,
        Restricted => 3,
        Halted => 4,
        Critical => 5,
    }
}
fn safe(row: &Row, v: View, t: Trial) -> bool {
    let Some(c) = &row.cover else { return false };
    let x = &row.sample;
    let n = x.w.btc_e8;
    c.at_ns == v.at_ns
        && c.reconciled
        && c.pending == 0
        && x.w.held == 0
        && c.fill == x.fill
        && c.stop == n
        && c.target == n
        && if n == 0 {
            x.order.is_empty() && c.open == 0 && c.additional == 0
        } else {
            !x.fill.is_empty() && c.open > 0
        }
        && c.open < v.aggregate
        && [v.day, v.week]
            .iter()
            .all(|p| !p.halted && p.room.is_some_and(|r| r > c.additional))
        && v.equity > ladder::bp(v.high, 10000 - u128::from(t.below_bp))
}

pub struct Log {
    p: Policy,
    rules: Rules,
    files: [Stream; 2],
    last: Option<(Row, State)>,
    ids: BTreeSet<u128>,
    proofs: BTreeSet<u128>,
    poison: bool,
}

macro_rules! put{
($b:ident,$($n:expr),+)=>{$($b.extend_from_slice(&($n).to_le_bytes());)+};
}

impl Log {
    pub fn create(a: &Path, b: &Path, p: Policy, rules: Rules) -> Result<Self> {
        Self::start(a, b, p, rules, None)
    }
    pub fn recover(a: &Path, b: &Path, p: Policy, rules: Rules, archive: &[Row]) -> Result<Self> {
        Self::start(a, b, p, rules, Some(archive))
    }
    fn start(a: &Path, b: &Path, p: Policy, rules: Rules, archive: Option<&[Row]>) -> Result<Self> {
        let mut h = p.header()?;
        if rules.version == 0 {
            return Err(Error::Binding);
        }
        put!(h, rules.version);
        if let Some(t) = rules.trial {
            if !(1..=300).contains(&t.below_bp) || t.dwell_ns == 0 {
                return Err(Error::Binding);
            }
            put!(h, 1u8, t.below_bp, t.dwell_ns);
        } else {
            h.push(0)
        }
        let new = archive.is_none();
        let a = stream::target(a, new)?;
        let b = stream::target(b, new)?;
        if a.starts_with(&b) || b.starts_with(&a) {
            return Err(Error::Binding);
        }
        if new {
            stream::initialize(&a)?;
            stream::initialize(&b)?
        }
        let files = [
            Stream::open(a.join("recovery.bin"), b"R12RP001", &h, new, true)?,
            Stream::open(b.join("recovery.bin"), b"R12RK001", &h, new, true)?,
        ];
        let mut l = Self {
            p,
            rules,
            files,
            last: None,
            ids: BTreeSet::new(),
            proofs: BTreeSet::new(),
            poison: false,
        };
        if let Some(rows) = archive {
            for r in rows {
                l.apply(r, true)?;
            }
            for f in &mut l.files {
                if f.read(b'D')?.is_some() {
                    return Err(Error::Replay);
                }
            }
        }
        for f in &l.files {
            f.check(true)?
        }
        Ok(l)
    }
    pub fn last(&self) -> Result<Option<State>> {
        if self.poison {
            return Err(Error::Poisoned);
        }
        for f in &self.files {
            f.check(false)?
        }
        Ok(self.last.as_ref().map(|(_, s)| *s))
    }
    /// None is an exact last-row retry. A denied request still records its mark.
    pub fn record(&mut self, row: &Row) -> Result<Option<State>> {
        self.last()?;
        if self.last.as_ref().is_some_and(|(r, _)| r == row) {
            return Ok(None);
        }
        self.apply(row, false).map(Some)
    }
    fn advance(&self, row: &Row, report: Report) -> State {
        let v = report.ladder;
        let x = &row.sample;
        let old = self.last.as_ref();
        let prior = old.map_or(Normal, |(_, s)| s.effective);
        let effective = prior.max(v.current);
        let mut s = State {
            report,
            prior,
            effective,
            since: None,
            outcome: Outcome::Observed,
        };
        if self
            .rules
            .trial
            .is_some_and(|t| effective != Normal && safe(row, v, t))
        {
            let since = old
                .and_then(|(r, prev)| {
                    let y = &r.sample;
                    let start = y.w.observed_ns.min(y.q.book).min(y.q.exchange);
                    let continuous = x.q.now < y.q.until
                        && x.q.now - start <= self.p.max_age_ns
                        && x.q.book > y.q.book
                        && x.q.exchange > y.q.exchange
                        && x.w.observed_ns > y.w.observed_ns
                        && y.q.sequence.checked_add(1) == Some(x.q.sequence)
                        && y.fill == x.fill;
                    prev.since.filter(|_| continuous)
                })
                .unwrap_or(v.at_ns);
            s.since = Some(since);
        }
        if let Some(d) = row.request {
            s.outcome = if self.ids.contains(&d.id) || self.proofs.contains(&d.evidence) {
                Outcome::Reused
            } else if !self.valid(d, &s) {
                Outcome::Binding
            } else {
                match (self.rules.trial, s.since) {
                    (None, _) => Outcome::Disabled,
                    (_, None) => Outcome::Blocked,
                    (Some(t), Some(since)) if v.at_ns - since < t.dwell_ns => Outcome::Waiting,
                    _ => {
                        s.effective = d.to;
                        s.since = None;
                        Outcome::Applied
                    }
                }
            }
        }
        s
    }
    fn valid(&self, d: Request, s: &State) -> bool {
        d.id != 0
            && d.evidence != 0
            && d.version == self.rules.version
            && d.history == self.p.history
            && d.number == s.report.number()
            && d.at_ns == s.report.ladder.at_ns
            && d.from == s.prior
            && code(d.from) == code(d.to) + 1
            && d.reason == if d.from == Critical { 2 } else { 1 }
    }
    fn apply(&mut self, row: &Row, replay: bool) -> Result<State> {
        let previous = self.last.as_ref().map(|(r, s)| (&r.sample, &s.report));
        let (r, mut b) = History::evaluate(&self.p, previous, &row.sample)?;
        if r.number() > 4096 {
            return Err(Error::Overflow);
        }
        let s = self.advance(row, r);
        encode(&mut b, row, s)?;
        self.poison = true;
        for f in &mut self.files {
            if replay {
                if f.read(b'D')?.as_ref() != Some(&b) {
                    return Err(Error::Replay);
                }
            } else {
                f.append(b'D', &b)?
            }
        }
        if !replay {
            for f in &self.files {
                f.check(false)?
            }
        }
        if let Some(d) = row.request {
            self.ids.insert(d.id);
            self.proofs.insert(d.evidence);
        }
        self.last = Some((row.clone(), s));
        self.poison = false;
        Ok(s)
    }
}

fn encode(b: &mut Vec<u8>, row: &Row, s: State) -> Result<()> {
    if let Some(c) = &row.cover {
        let len = u8::try_from(c.fill.len()).map_err(|_| Error::Binding)?;
        put!(
            b,
            1u8,
            c.at_ns,
            u8::from(c.reconciled),
            c.pending,
            c.stop,
            c.target,
            c.open,
            c.additional,
            len
        );
        b.extend_from_slice(c.fill.as_bytes())
    } else {
        b.push(0)
    }
    if let Some(d) = row.request {
        put!(
            b,
            1u8,
            d.id,
            d.evidence,
            d.history,
            d.version,
            d.number,
            d.at_ns,
            code(d.from),
            code(d.to),
            d.reason
        );
    } else {
        b.push(0)
    }
    let v = s.report.ladder;
    for p in [v.day, v.week] {
        put!(
            b,
            u8::from(p.opening.is_some()),
            p.opening.unwrap_or_default(),
            p.room.unwrap_or_default(),
            u8::from(p.halted)
        );
    }
    put!(
        b,
        code(v.current),
        code(v.tier),
        code(s.prior),
        code(s.effective),
        s.since.unwrap_or_default(),
        s.outcome as u8
    );
    Ok(())
}

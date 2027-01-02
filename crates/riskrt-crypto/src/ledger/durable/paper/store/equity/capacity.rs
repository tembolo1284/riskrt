//! Single-entry BTC paper risk, anchored at one flat cut. No order authority.
mod wire;
use super::{
    Disk, History, Stream,
    sizing::{self, Long, Outcome, Scale},
};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bps: u16,
    pub scale: Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Leg {
    Entry = 1,
    Stop = 2,
    Target = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Reserve(Long),
    Fill {
        leg: Leg,
        execution: u128,
        cash: u128,
        lots: u64,
    },
    CancelRequested,
    Cancelled {
        remaining: u64,
    },
    Protection {
        after_fill: u64,
        stop: u64,
        target: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub sequence: u64,
    pub order: u128,
    pub event: Event,
}

#[derive(Debug)]
pub enum Fault {
    Storage(Disk),
    Anchor,
    Terms(sizing::Failure),
    Replay,
    Poisoned,
    Full,
    Frozen,
    Limit {
        max_lots: u64,
        occupied: bool,
        aggregate: bool,
        model: Outcome,
    },
}
impl From<Disk> for Fault {
    fn from(e: Disk) -> Self {
        Self::Storage(e)
    }
}
type Result<T> = std::result::Result<T, Fault>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Recorded,
    Retry,
    Review,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub order: u128,
    pending: u64,
    open: u64,
    pub covered: u64,
    pub cancelling: bool,
    pub frozen: bool,
    pub cap: u128,
    last_fill: u64,
    loss: u128,
    debit: u128,
}
impl State {
    pub fn lots(&self) -> (u64, u64) {
        (self.pending, self.open)
    }
    /// Pending risk, open risk and pending entry cash, all USD18.
    pub fn charges(&self) -> (u128, u128, u128) {
        let n = u128::from(self.pending);
        (
            n * self.loss,
            u128::from(self.open) * self.loss,
            n * self.debit,
        )
    }
    pub fn gap(&self) -> bool {
        self.covered != self.open
    }
}

pub struct Book<'a> {
    h: &'a mut History,
    limits: Limits,
    files: [Stream; 2],
    rows: Vec<Row>,
    state: State,
    poison: bool,
}

impl<'a> Book<'a> {
    pub fn create(h: &'a mut History, limits: Limits) -> Result<Self> {
        Self::start(h, limits, None)
    }
    pub fn recover(h: &'a mut History, limits: Limits, archive: &[Row]) -> Result<Self> {
        Self::start(h, limits, Some(archive))
    }
    fn start(h: &'a mut History, limits: Limits, archive: Option<&[Row]>) -> Result<Self> {
        let r = h.last().map_err(|_| Fault::Anchor)?.ok_or(Fault::Anchor)?;
        if r.number() != 1 || !(1..=100).contains(&limits.bps) {
            return Err(Fault::Anchor);
        }
        let e = r.equity();
        let b = u128::from(limits.bps);
        let cap = e / 10000 * b + e % 10000 * b / 10000;
        let files = wire::files(h, limits, archive.is_none())?;
        let mut book = Self {
            h,
            limits,
            files,
            rows: Vec::new(),
            state: State {
                cap,
                ..State::default()
            },
            poison: false,
        };
        if let Some(rows) = archive {
            for &row in rows {
                if book.process(row, true)? == Change::Retry {
                    return Err(Fault::Replay);
                }
            }
            for f in &mut book.files {
                if f.read(b'R')?.is_some() {
                    return Err(Fault::Replay);
                }
            }
        }
        book.check(true)?;
        Ok(book)
    }
    fn check(&self, sync: bool) -> Result<()> {
        if self.poison {
            return Err(Fault::Poisoned);
        }
        self.h.check(false).map_err(|_| Fault::Anchor)?;
        for f in &self.files {
            f.check(sync)?
        }
        Ok(())
    }
    pub fn state(&self) -> Result<State> {
        self.check(false)?;
        Ok(self.state)
    }
    pub fn record(&mut self, row: Row) -> Result<Change> {
        self.check(false)?;
        self.process(row, false)
    }
    fn process(&mut self, row: Row, replay: bool) -> Result<Change> {
        if self.rows.contains(&row) {
            return Ok(Change::Retry);
        }
        if self.state.frozen {
            return Err(Fault::Frozen);
        }
        if self.rows.len() >= 4096 {
            return Err(Fault::Full);
        }
        let mut s = self.state;
        if row.sequence != self.rows.len() as u64 + 1
            || row.order == 0
            || !self.advance(row, &mut s)?
        {
            s = self.state;
            s.frozen = true;
            s.covered = 0;
        }
        let bytes = wire::encode(row, s);
        self.poison = true;
        for f in &mut self.files {
            if replay {
                if f.read(b'R')?.as_ref() != Some(&bytes) {
                    return Err(Fault::Replay);
                }
            } else {
                f.append(b'R', &bytes)?
            }
        }
        if !replay {
            for f in &self.files {
                f.check(false)?
            }
        }
        self.rows.push(row);
        self.state = s;
        self.poison = false;
        Ok(if s.frozen {
            Change::Review
        } else {
            Change::Recorded
        })
    }

    fn advance(&self, row: Row, s: &mut State) -> Result<bool> {
        use Event::*;
        if let Reserve(x) = row.event {
            if row.order == s.order {
                return Ok(false);
            }
            let sample = &self.h.last.as_ref().ok_or(Fault::Anchor)?.0;
            let a = self
                .h
                .size_long(sample, x, self.limits.scale)
                .map_err(Fault::Terms)?
                .estimate;
            let (pending, open, _) = s.charges();
            let free = s.cap - pending - open;
            let room = u64::try_from(free / a.loss_per_lot).unwrap_or(u64::MAX);
            let occupied = s.order != 0;
            let max_lots = if occupied { 0 } else { room.min(a.max_lots) };
            if x.lots > max_lots || a.outcome != Outcome::WithinModel {
                return Err(Fault::Limit {
                    max_lots,
                    occupied,
                    aggregate: a.loss > free,
                    model: a.outcome,
                });
            }
            s.order = row.order;
            s.pending = x.lots;
            s.loss = a.loss_per_lot;
            s.debit = (a.principal + a.entry_fee) / u128::from(x.lots);
            return Ok(true);
        }
        if row.order != s.order {
            return Ok(false);
        }
        match row.event {
            CancelRequested if s.pending > 0 && !s.cancelling => s.cancelling = true,
            Cancelled { remaining } if s.cancelling && remaining == s.pending && remaining > 0 => {
                s.pending = 0;
                s.cancelling = false;
            }
            Protection {
                after_fill,
                stop,
                target,
            } if s.open > 0 && after_fill == s.last_fill && stop == s.open && target == s.open => {
                s.covered = s.open
            }
            Fill {
                leg,
                execution,
                cash,
                lots,
            } => {
                if lots == 0
                    || execution == 0
                    || cash == 0
                    || self.rows.iter().any(|r| {
                        matches!(r.event,
Fill{execution:e,cash:c,..} if e==execution||c==cash)
                    })
                {
                    return Ok(false);
                }
                match leg {
                    Leg::Entry if lots <= s.pending => {
                        s.pending -= lots;
                        s.open += lots;
                        if s.pending == 0 {
                            s.cancelling = false
                        }
                    }
                    Leg::Stop | Leg::Target if lots <= s.covered => s.open -= lots,
                    _ => return Ok(false),
                }
                s.last_fill = row.sequence;
                s.covered = 0;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl Book<'_> {
    /// Review only. Recheck the historical anchor and the actual reservation state.
    pub fn review_long(&self, expected: &super::Sample, x: Long) -> Result<super::ladder::Review> {
        use super::ladder::{self, Charges, Context};
        let s = self.state()?;
        let (sample, r) = self.h.last.as_ref().ok_or(Fault::Anchor)?;
        if sample != expected {
            return Err(Fault::Anchor);
        }
        let (pending, open, _) = s.charges();
        ladder::assess(
            r.ladder,
            x,
            Context {
                cap: s.cap,
                scale: self.limits.scale,
                charges: Charges {
                    pending,
                    open,
                    additional: 0,
                },
                occupied: s.order != 0,
                uncertain: s.frozen,
                gap: s.gap(),
                unmarked: s.open > 0,
            },
        )
        .map_err(Fault::Terms)
    }
}

pub mod bracket;

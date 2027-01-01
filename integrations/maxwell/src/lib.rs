//! Historical SPOT1 paper marks. No executable price or inventory authority.
use Error::*;
use riskrt_crypto::{Asset, AssetExposure, AssetState, Units, marked_exposure};
use std::io::{BufRead, Read};
const LIMIT: u64 = 3_000_000_000;
const CENT: u64 = 1_000_000;
const PRODUCTS: [&str; 3] = ["BTC-USD", "ETH-USD", "SOL-USD"];
const ASSETS: [Asset; 3] = [Asset::Btc, Asset::Eth, Asset::Sol];

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Wire,
    Order,
    Clock,
    Closed,
    Incomplete,
    Io,
    Value,
}
type Result<T> = std::result::Result<T, Error>;
fn require(ok: bool, e: Error) -> Result<()> {
    if ok { Ok(()) } else { Err(e) }
}
fn add(x: u64, y: u64) -> Result<u64> {
    x.checked_add(y).ok_or(Clock)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Time {
    pub wall: u64,
    pub mono: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    Ack,
    Snapshot,
    Update,
    Heartbeat,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Source {
    seq: u64,
    rx: u64,
    ex: u64,
    frame: Frame,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Top {
    pub bid: u64,
    pub bid_size: u64,
    pub ask: u64,
    pub ask_size: u64,
}
enum State {
    Unavailable,
    End,
    Fault,
    Quote(Top, u64, u64),
}
struct Event {
    n: u64,
    i: usize,
    id: u64,
    src: Source,
    state: State,
}

struct Fields<'a>(std::str::Split<'a, char>);
impl<'a> Fields<'a> {
    fn get(&mut self, key: &str) -> Result<&'a str> {
        self.0.next().and_then(|s| s.strip_prefix(key)).ok_or(Wire)
    }
    fn num(&mut self, key: &str) -> Result<u64> {
        let s = self.get(key)?;
        require(
            (s == "0" || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit()),
            Wire,
        )?;
        s.parse().map_err(|_| Wire)
    }
}
fn parse(row: &[u8]) -> Result<Event> {
    require(row.len() <= 512, Wire)?;
    let line = std::str::from_utf8(row)
        .map_err(|_| Wire)?
        .strip_suffix('\n')
        .ok_or(Wire)?;
    let mut f = Fields(line.split(' '));
    require(f.0.next() == Some("SPOT1"), Wire)?;
    let n = f.num("n=")?;
    let p = f.get("product=")?;
    let i = PRODUCTS.iter().position(|&x| x == p).ok_or(Wire)?;
    require(f.num("stream=")? == 9 + i as u64, Wire)?;
    let id = f.num("session=")?;
    let seq = f.num("sequence=")?;
    let rx = f.num("receive_ns=")?;
    let ex = f.num("exchange_ns=")?;
    require(rx > 0 && ex > 0 && rx.abs_diff(ex) < LIMIT, Clock)?;
    require(f.num("price_dp=")? == 8 && f.num("size_dp=")? == 8, Wire)?;
    let frame = match f.get("frame=")? {
        "Ack" => Frame::Ack,
        "Snapshot" => Frame::Snapshot,
        "Update" => Frame::Update,
        "Heartbeat" => Frame::Heartbeat,
        _ => return Err(Wire),
    };
    let state = match f.get("state=")? {
        "invalid" => match f.get("reason=")? {
            "Unavailable" => State::Unavailable,
            "End" => State::End,
            "Fault" => State::Fault,
            _ => return Err(Wire),
        },
        "quote" => {
            let t = Top {
                bid: f.num("bid_e8=")?,
                bid_size: f.num("bid_size_e8=")?,
                ask: f.num("ask_e8=")?,
                ask_size: f.num("ask_size_e8=")?,
            };
            require(
                t.bid > 0
                    && t.bid < t.ask
                    && t.ask <= i64::MAX as u64
                    && t.bid.is_multiple_of(CENT)
                    && t.ask.is_multiple_of(CENT)
                    && t.bid_size > 0
                    && t.ask_size > 0,
                Wire,
            )?;
            State::Quote(t, f.num("book_age_ns=")?, f.num("ttl_ns=")?)
        }
        _ => return Err(Wire),
    };
    require(f.0.next().is_none(), Wire)?;
    Ok(Event {
        n,
        i,
        id,
        src: Source { seq, rx, ex, frame },
        state,
    })
}

#[derive(Default)]
struct Slot {
    id: u64,
    next: u64,
    last: Option<Source>,
    acks: u8,
    snapshot: bool,
    beat: bool,
    update: Option<Source>,
    ended: bool,
    top: Option<Top>,
    age: u64,
    n: u64,
    until: Time,
    depth_until: u64,
}
impl Slot {
    fn push(&mut self, e: Event, now: Time) -> Result<()> {
        let s = e.src;
        require(!self.ended && e.id == self.id, Order)?;
        require(s.rx <= now.wall, Clock)?;
        if matches!(e.state, State::Fault) {
            require(self.top.take().is_some() && self.last == Some(s), Order)?;
            self.ended = true;
            return Ok(());
        }
        require(
            s.seq == self.next && self.last.is_none_or(|x| s.rx >= x.rx),
            Order,
        )?;
        self.next += 1;
        self.last = Some(s);
        self.n = e.n;
        let had_beat = self.beat;
        match s.frame {
            Frame::Ack if self.acks < 2 => self.acks += 1,
            Frame::Snapshot if !self.snapshot => self.snapshot = true,
            Frame::Update if self.snapshot => {
                self.update = Some(s);
                let end = add(s.rx.min(s.ex), LIMIT)?;
                self.depth_until = add(now.mono, end.saturating_sub(now.wall))?;
            }
            Frame::Heartbeat if self.acks == 2 => self.beat = true,
            _ => return Err(Order),
        }
        let prev = self.top.take();
        match e.state {
            State::Unavailable => {}
            State::End => {
                require(self.update.is_some() && self.beat, Order)?;
                self.ended = true;
            }
            State::Quote(t, age, ttl) => {
                let u = self.update.ok_or(Order)?;
                require(
                    self.beat && ttl > 0 && add(age, ttl)? <= LIMIT - u.rx.saturating_sub(u.ex),
                    Wire,
                )?;
                if s.frame == Frame::Update {
                    require(age == 0, Wire)?
                } else {
                    require(
                        s.frame == Frame::Heartbeat
                            && (!had_beat || prev.is_some_and(|x| x == t && age >= self.age)),
                        Order,
                    )?
                }
                let deadline = add(s.rx, ttl)?.min(add(u.rx.min(u.ex), LIMIT)?);
                let mono = self
                    .depth_until
                    .min(add(now.mono, deadline.saturating_sub(now.wall))?);
                // A heartbeat refreshes only the heartbeat clock.
                if s.frame == Frame::Heartbeat {
                    self.depth_until = mono
                }
                self.until = Time {
                    wall: deadline,
                    mono,
                };
                self.top = Some(t);
                self.age = age;
            }
            State::Fault => return Err(Order),
        }
        Ok(())
    }
}

/// All times and the fixed worst-case clock error are in nanoseconds.
pub struct Marks {
    slots: [Slot; 3],
    base: u64,
    drill: bool,
    n: u64,
    now: Time,
    error: u64,
    closed: bool,
    fault: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Mark {
    pub publication: u64,
    pub session: u64,
    pub sequence: u64,
    pub received_ns: u64,
    pub exchange_ns: u64,
    pub book_ns: u64,
    pub book_age_ns: u64,
    pub top: Top,
    pub exposure: AssetExposure,
}
impl Marks {
    pub fn new(base: u64, drill: bool, error: u64) -> Result<Self> {
        add(base, 8)?;
        require(error < LIMIT, Clock)?;
        Ok(Self {
            slots: [base, base + 3, base + 6].map(|id| Slot {
                id,
                ..Slot::default()
            }),
            base,
            drill,
            n: 0,
            now: Time::default(),
            error,
            closed: false,
            fault: false,
        })
    }
    fn tick(&mut self, t: Time) -> Result<()> {
        require(!self.closed, Closed)?;
        if t.wall < self.now.wall
            || t.mono < self.now.mono
            || t.wall.checked_add(self.error).is_none()
        {
            self.close();
            return Err(Clock);
        }
        self.now = t;
        Ok(())
    }
    /// Discard the entire run on EOF, disconnect or reader failure.
    pub fn close(&mut self) {
        self.slots = Default::default();
        self.closed = true
    }
    pub fn push(&mut self, row: &[u8], time: Time) -> Result<Asset> {
        let r = parse(row).and_then(|e| self.apply(e, time));
        if r.is_err() {
            self.close()
        }
        r
    }
    fn apply(&mut self, e: Event, time: Time) -> Result<Asset> {
        self.tick(time)?;
        require(e.n == self.n + 1 && e.n <= 8192, Order)?;
        self.n = e.n;
        let i = e.i;
        let s = &mut self.slots[i];
        if i == 1 && self.drill && s.ended && s.id == self.base + 3 && e.id == self.base + 4 {
            *s = Slot {
                id: e.id,
                ..Slot::default()
            };
        }
        self.fault |= matches!(e.state, State::Fault);
        s.push(
            e,
            Time {
                wall: time.wall + self.error,
                ..time
            },
        )?;
        Ok(ASSETS[i])
    }
    /// Upper exposure on settled E8 lots. Always requery at the decision time.
    pub fn mark(&mut self, asset: Asset, lots: u64, time: Time) -> Result<Option<Mark>> {
        self.tick(time)?;
        let i = ASSETS.iter().position(|&a| a == asset).ok_or(Wire)?;
        let s = &self.slots[i];
        let Some(top) = s.top else { return Ok(None) };
        if time.wall + self.error >= s.until.wall || time.mono >= s.until.mono {
            return Ok(None);
        }
        let u = s.update.ok_or(Order)?;
        let src = s.last.ok_or(Order)?;
        let exposure = marked_exposure(
            asset,
            &AssetState {
                units: Units {
                    quantity_atoms: 1,
                    quantity_scale: 8,
                    price_atoms: 1,
                    price_scale: 2,
                },
                position_lots: lots,
                available_lots: 0,
                mark_ticks: top.ask / CENT,
                mark_observed_at: u.rx / 1_000_000_000,
            },
        )
        .map_err(|_| Value)?;
        Ok(Some(Mark {
            publication: s.n,
            session: s.id,
            sequence: src.seq,
            received_ns: src.rx,
            exchange_ns: src.ex,
            book_ns: u.rx,
            book_age_ns: s.age,
            top,
            exposure,
        }))
    }
    /// Consume the run. A fault is never a successful terminal record.
    pub fn finish(self) -> Result<()> {
        require(
            !self.closed
                && !self.fault
                && self.slots.iter().all(|s| s.ended)
                && (!self.drill || self.slots[1].id == self.base + 4),
            Incomplete,
        )
    }
}

/// Validate a whole retained recording before returning historical observations.
/// Simulate delivery at the running maximum source receive time.
pub fn replay(
    mut input: impl BufRead,
    base: u64,
    drill: bool,
    lots: [u64; 3],
) -> Result<Vec<Mark>> {
    let mut marks = Marks::new(base, drill, 0)?;
    let mut row = Vec::new();
    let mut out = Vec::new();
    loop {
        row.clear();
        if input
            .by_ref()
            .take(513)
            .read_until(b'\n', &mut row)
            .map_err(|_| Io)?
            == 0
        {
            break;
        }
        let e = parse(&row)?;
        let qty = lots[e.i];
        let wall = e.src.rx.max(marks.now.wall);
        let time = Time { wall, mono: wall };
        let a = marks.apply(e, time)?;
        if let Some(m) = marks.mark(a, qty, time)? {
            out.push(m)
        }
    }
    marks.finish()?;
    Ok(out)
}

#[cfg(unix)]
impl Marks {
    /// Requery BTC at the historical evaluation instant. Stream 9 supplies the bid.
    pub fn paper_equity(
        &mut self,
        p: &riskrt_crypto::ledger::durable::paper::PaperCoordinator,
        w: riskrt_crypto::ledger::durable::paper::equity::Wallet,
        t: Time,
    ) -> std::result::Result<
        riskrt_crypto::ledger::durable::paper::equity::Sample,
        riskrt_crypto::ledger::durable::paper::equity::Error,
    > {
        use riskrt_crypto::ledger::durable::paper::equity::{Bid, Error};
        let m = self
            .mark(Asset::Btc, w.btc_e8, t)
            .map_err(|_| Error::Clock)?
            .ok_or(Error::Clock)?;
        let u = self.slots[0].until;
        let remaining = (u.wall - t.wall - self.error).min(u.mono - t.mono);
        p.equity_sample(
            w,
            Bid {
                session: m.session,
                publication: m.publication,
                sequence: m.sequence,
                received: m.received_ns,
                exchange: m.exchange_ns,
                book: m.book_ns,
                now: t.wall,
                until: t.wall + remaining,
                cents: m.top.bid / CENT,
                size_e8: m.top.bid_size,
            },
        )
    }
}

#[cfg(unix)]
mod bracket;

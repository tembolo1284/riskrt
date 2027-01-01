//! Historical and synthetic BTC entry reviews. No execution authority.
use super::sizing::{self, Estimate, Long, Scale};

const DAY: u64 = 86_400_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Normal,
    Caution,
    Defensive,
    Restricted,
    Halted,
    Critical,
}

impl Tier {
    pub fn scale(self) -> Scale {
        match self {
            Self::Normal => Scale::Full,
            Self::Caution => Scale::ThreeQuarters,
            Self::Defensive => Scale::Half,
            Self::Restricted => Scale::Quarter,
            Self::Halted | Self::Critical => Scale::Frozen,
        }
    }
}

// Floor at the final atom. All factors are at most 10000.
pub(super) fn bp(v: u128, k: u128) -> u128 {
    v / 10000 * k + v % 10000 * k / 10000
}

fn classify(h: u128, e: u128) -> Tier {
    use Tier::*;
    for (threshold, tier) in [
        (1500, Critical),
        (1000, Halted),
        (800, Restricted),
        (500, Defensive),
        (300, Caution),
    ] {
        if e <= bp(h, 10000 - threshold) {
            return tier;
        }
    }
    Normal
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Period {
    pub opening: Option<u128>,
    pub halted: bool,
    pub room: Option<u128>,
}

impl Period {
    fn update(prev: Option<Self>, boundary: bool, e: u128, k: u128) -> Self {
        let mut p = prev.unwrap_or_else(|| Self {
            opening: boundary.then_some(e),
            ..Self::default()
        });
        if let Some(o) = p.opening {
            p.halted |= e <= bp(o, 10000 - k);
            p.room = Some(if p.halted {
                0
            } else {
                e.saturating_sub(o - bp(o, k))
            });
        }
        p
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub at_ns: u64,
    pub equity: u128,
    pub high: u128,
    pub current: Tier,
    pub tier: Tier,
    pub day: Period,
    pub week: Period,
    pub budget: u128,
    pub aggregate: u128,
}

pub(super) fn step(prev: Option<View>, t: u64, e: u128) -> View {
    let high = prev.map_or(e, |p| p.high.max(e));
    let current = classify(high, e);
    let tier = prev.map_or(current, |p| p.tier.max(current));
    let midnight = t.is_multiple_of(DAY);
    // Unix day zero was Thursday. Monday starts a new week.
    let week_id = |n: u64| (n / DAY + 3) / 7;
    let mut day = Period::update(
        prev.filter(|p| p.at_ns / DAY == t / DAY).map(|p| p.day),
        midnight,
        e,
        150,
    );
    let mut week = Period::update(
        prev.filter(|p| week_id(p.at_ns) == week_id(t))
            .map(|p| p.week),
        midnight && (t / DAY + 3).is_multiple_of(7),
        e,
        300,
    );
    if let Some(p) = prev {
        day.halted |= day.opening.is_none() && p.day.halted;
        week.halted |= week.opening.is_none() && p.week.halted;
    }
    View {
        at_ns: t,
        equity: e,
        high,
        current,
        tier,
        day,
        week,
        budget: tier.scale().budget(e),
        aggregate: e / 100,
    }
}

/// USD18. Open is original entry risk. Additional is remaining loss from the mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Charges {
    pub pending: u128,
    pub open: u128,
    pub additional: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Drawdown,
    MissingDay,
    MissingWeek,
    DayHalt,
    WeekHalt,
    DayRoom,
    WeekRoom,
    Trade,
    Cash,
    Aggregate,
    Occupied,
    Conflict,
    ProtectionGap,
    MissingMark,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Review {
    pub view: View,
    pub proposal: Long,
    pub estimate: Estimate,
    pub reasons: Vec<Reason>,
    pub aggregate_left: u128,
    pub day_left: Option<u128>,
    pub week_left: Option<u128>,
    pub max_lots: Option<u64>,
}

impl Review {
    pub fn fits(&self) -> bool {
        self.reasons.is_empty() && self.max_lots.is_some_and(|n| self.proposal.lots <= n)
    }
}

pub(super) struct Context {
    pub cap: u128,
    pub scale: Scale,
    pub charges: Charges,
    pub occupied: bool,
    pub uncertain: bool,
    pub gap: bool,
    pub unmarked: bool,
}

pub(super) fn assess(v: View, x: Long, c: Context) -> Result<Review, sizing::Failure> {
    use Reason::*;
    let e = v.equity;
    let scale = if c.scale.budget(e) < v.budget {
        c.scale
    } else {
        v.tier.scale()
    };
    let a = sizing::calculate(e, x, scale)?;
    let z = c.charges;
    let aggregate_left = v
        .aggregate
        .min(c.cap)
        .saturating_sub(z.pending)
        .saturating_sub(z.open);
    let mut reasons = Vec::new();
    for (flag, why) in [
        (v.tier >= Tier::Halted, Drawdown),
        (v.day.opening.is_none(), MissingDay),
        (v.week.opening.is_none(), MissingWeek),
        (v.day.halted, DayHalt),
        (v.week.halted, WeekHalt),
        (a.loss > a.budget, Trade),
        (a.principal + a.entry_fee > e, Cash),
        (a.loss > aggregate_left, Aggregate),
        (c.occupied, Occupied),
        (c.uncertain, Conflict),
        (c.gap, ProtectionGap),
        (c.unmarked, MissingMark),
    ] {
        if flag {
            reasons.push(why)
        }
    }
    let left = |p: Period| {
        p.room
            .filter(|_| !c.unmarked)
            .map(|m| m.saturating_sub(z.pending).saturating_sub(z.additional))
    };
    let (day_left, week_left) = (left(v.day), left(v.week));
    let mut room = aggregate_left;
    for (remaining, why) in [(day_left, DayRoom), (week_left, WeekRoom)] {
        if let Some(n) = remaining {
            room = room.min(n);
            if a.loss > n {
                reasons.push(why)
            }
        }
    }
    let max_lots = if day_left.is_none() || week_left.is_none() || c.uncertain || c.gap {
        None
    } else if c.occupied {
        Some(0)
    } else {
        Some(
            a.max_lots
                .min(u64::try_from(room / a.loss_per_lot).unwrap_or(u64::MAX)),
        )
    };
    Ok(Review {
        view: v,
        proposal: x,
        estimate: a,
        reasons,
        aggregate_left,
        day_left,
        week_left,
        max_lots,
    })
}

#[derive(Debug)]
pub enum Error {
    Path,
    Terms(sizing::Failure),
}

/// Synthetic (sequence, UTC nanoseconds, equity atoms) from observation one.
pub fn scenario(rows: &[(u64, u64, u128)], charges: Charges, x: Long) -> Result<Review, Error> {
    let mut prev = None;
    for (i, &(n, t, e)) in rows.iter().enumerate() {
        if n != i as u64 + 1 || t == 0 || prev.is_some_and(|v: View| t <= v.at_ns) {
            return Err(Error::Path);
        }
        prev = Some(step(prev, t, e));
    }
    let v = prev.ok_or(Error::Path)?;
    assess(
        v,
        x,
        Context {
            cap: v.aggregate,
            scale: Scale::Full,
            charges,
            occupied: charges != Charges::default(),
            uncertain: false,
            gap: false,
            unmarked: false,
        },
    )
    .map_err(Error::Terms)
}

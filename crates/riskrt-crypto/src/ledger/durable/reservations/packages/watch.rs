//! Opt-in supervision of verified paper fills. Never issues a plan.
use super::{Approval, Config, Error, Issuer, PairFill, Result, Risk, Role, State, watch_wire};
use crate::{Asset, basis::unmatched_cents};

const SECOND: u64 = 1_000_000_000;

/// Post-fill escalation levels, independent of the hard pre-trade limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExposureLimits {
    pub asset: Asset,
    pub max_base_atoms: u128,
    pub max_usd_cents: u128,
    pub max_duration_ns: u64,
    pub max_mark_age_ns: u64,
}
/// Trusted independent spot price in the pinned instrument's ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpotMark {
    pub asset: Asset,
    pub ticks: u64,
    pub at_ns: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Alerts {
    pub size: bool,
    pub usd: bool,
    pub duration: bool,
    pub market: bool,
    pub uncertain: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExposureReview {
    pub approval_id: (u128, u64),
    pub sequence: u64,
    pub now_ns: u64,
    pub mark: Option<SpotMark>,
    pub net_base_atoms: i128,
    pub current_cents: Option<u128>,
    /// Largest absolute residual since the previous review, including its opening residual.
    pub peak_base_atoms: u128,
    pub peak_cents: Option<u128>,
    pub since_ns: Option<u64>,
    pub longest_ns: u64,
    /// Breaches remain visible through recovery and subsequent offsetting fills.
    pub alerts: Alerts,
}
impl ExposureReview {
    pub fn escalated(&self) -> bool {
        self.alerts != Alerts::default()
    }
}

impl Config {
    /// Select at creation and on every recovery. Never change a running history.
    pub fn with_exposure_limits(mut self, limits: ExposureLimits) -> Result<Self> {
        if self.checkpoint.limits.is_some() {
            return Err(Error::Binding);
        }
        self.checkpoint.limits = Some(limits);
        self.validate_watch()?;
        Ok(self)
    }
    pub(super) fn validate_watch(&self) -> Result<()> {
        if let Some(l) = self.checkpoint.limits
            && (!self.opening.universe.spot.contains_key(&l.asset)
                || l.max_duration_ns == 0
                || l.max_mark_age_ns == 0
                || l.max_mark_age_ns.div_ceil(SECOND) > self.opening.universe.max_age_seconds)
        {
            return Err(Error::Binding);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Watch {
    since: Option<u64>,
    pub(super) last_ns: u64,
    longest: u64,
    peak: i128,
    net: i128,
    alerts: Alerts,
    valid_mark: Option<SpotMark>,
    pub(super) last: Option<ExposureReview>,
    pub(super) dirty: bool,
}
impl Watch {
    fn elapsed(&mut self, ns: u64) {
        if let Some(t) = self.since {
            self.longest = self.longest.max(ns - t);
        }
    }
    pub(super) fn fill(&mut self, net: i128, ns: u64) {
        self.dirty = true;
        self.alerts.uncertain |= ns < self.last_ns;
        self.last_ns = self.last_ns.max(ns);
        self.elapsed(self.last_ns);
        self.since = if net == 0 {
            None
        } else {
            Some(self.since.map_or(ns, |t| t.min(ns)))
        };
        self.net = net;
        if net.unsigned_abs() > self.peak.unsigned_abs() {
            self.peak = net
        }
    }
}

impl Issuer {
    /// Historical diagnostics only. A partially recorded poll needs a fresh review.
    pub fn last_review(&self, now: u64) -> Result<Option<ExposureReview>> {
        let s = self.current(now)?;
        if s.config.checkpoint.limits.is_none() {
            return Err(Error::Binding);
        }
        if s.watch.dirty {
            return Err(Error::Diverged);
        }
        Ok(s.watch.last)
    }
    /// Caller supplies both complete verified histories and a trusted Unix clock.
    /// Poll on a timer too, even when there is no new execution.
    pub fn monitor(
        &mut self,
        a: &Approval,
        spot: &[PairFill],
        linear: &[PairFill],
        mark: Option<SpotMark>,
        now_ns: u64,
    ) -> Result<ExposureReview> {
        self.monitor_all(a, [spot, linear, &[]], mark, now_ns)
    }
    /// Pass complete, ordered histories, including the independent hedge.
    pub fn monitor_all(
        &mut self,
        a: &Approval,
        all: [&[PairFill]; 3],
        mark: Option<SpotMark>,
        now_ns: u64,
    ) -> Result<ExposureReview> {
        let [spot, linear, hedge] = all;
        let now = now_ns / SECOND;
        let s = self.current(now)?;
        if s.config.checkpoint.limits.is_none() || s.observed()? != a {
            return Err(Error::Binding);
        }
        if spot.is_empty() && linear.is_empty() {
            return Err(Risk::Active.into());
        }
        if now_ns < s.watch.last_ns
            || all
                .iter()
                .any(|v| v.last().is_some_and(|f| f.timestamp_ns > now_ns))
        {
            return Err(Risk::Time.into());
        }
        let gap = s.watch.dirty;
        if let Some(old) = s.watch.last
            && old.now_ns == now_ns
        {
            if !gap
                && old.mark == mark
                && old.sequence == s.progress.sequence
                && self.recorded_fills(Role::Spot, now)? == spot
                && self.recorded_fills(Role::Linear, now)? == linear
                && s.execution.fills == hedge
            {
                return Ok(old);
            }
            return Err(Risk::Conflict.into());
        }
        self.sync_history(a, all, now, now_ns)?;
        let mut state = self.state.take().ok_or(Error::Poisoned)?;
        let (x, c, r) = state.sample(now_ns, mark, gap)?;
        self.files.append_encoded(&c, &r)?;
        self.state = Some(state);
        Ok(x)
    }
}

impl State {
    fn sample(
        &mut self,
        ns: u64,
        mark: Option<SpotMark>,
        gap: bool,
    ) -> Result<(ExposureReview, Vec<u8>, Vec<u8>)> {
        let a = self.observed()?.clone();
        let l = self.config.checkpoint.limits.ok_or(Error::Binding)?;
        let p = &mut self.progress;
        let w = &mut self.watch;
        if !self.fills.started()
            || ns / SECOND < p.at
            || ns < w.last_ns
            || w.last.is_some_and(|r| ns <= r.now_ns)
            || (gap && !w.dirty)
        {
            return Err(Error::Diverged);
        }
        let u = *self
            .config
            .opening
            .universe
            .spot
            .get(&l.asset)
            .ok_or(Risk::Scope)?;
        let valid = mark.filter(|m| {
            m.asset == l.asset
                && m.ticks != 0
                && m.at_ns != 0
                && m.at_ns <= ns
                && ns - m.at_ns < l.max_mark_age_ns
                && w.valid_mark
                    .is_none_or(|old| m.at_ns > old.at_ns || *m == old)
        });
        if valid.is_some() {
            w.valid_mark = valid
        }
        let price = |base| valid.and_then(|m| unmatched_cents(base, m.ticks, u));
        let current_cents = price(w.net);
        let peak_cents = price(w.peak);
        w.elapsed(ns);
        w.alerts.size |= w.peak.unsigned_abs() > l.max_base_atoms;
        w.alerts.usd |= peak_cents.is_some_and(|v| v > l.max_usd_cents);
        w.alerts.duration |= w.longest >= l.max_duration_ns;
        w.alerts.market |= current_cents.is_none() || peak_cents.is_none();
        w.alerts.uncertain |= gap
            || p.pending().is_some()
            || (self.execution.receipt.is_none()
                && self.hedge.as_ref().is_some_and(|h| h.used.is_some()));
        p.sequence = p.sequence.checked_add(1).ok_or(Risk::Overflow)?;
        p.at = ns / SECOND;
        let x = ExposureReview {
            approval_id: a.id(),
            sequence: p.sequence,
            now_ns: ns,
            mark,
            net_base_atoms: w.net,
            current_cents,
            peak_base_atoms: w.peak.unsigned_abs(),
            peak_cents,
            since_ns: w.since,
            longest_ns: w.longest,
            alerts: w.alerts,
        };
        w.peak = w.net;
        w.longest = 0;
        w.dirty = false;
        w.last_ns = ns;
        w.last = Some(x);
        let (c, r) = watch_wire::encode(&a, p, &x, gap);
        Ok((x, c, r))
    }
    pub(super) fn replay_sample(&mut self, c: &[u8], r: &[u8]) -> Result<()> {
        let (ns, mark, gap) = watch_wire::decode(c)?;
        let (_, cmd, receipt) = self.sample(ns, mark, gap)?;
        if c != cmd || r != receipt {
            return Err(Error::Diverged);
        }
        Ok(())
    }
}

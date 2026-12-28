use super::{
    Approval, Config, Error, Issuer, Opening, Progress, Result, Risk, Role, State, fill_wire,
};
use crate::{basis::total_base, ledger::exact_quote_atoms};
use std::{collections::BTreeSet, path::Path};

/// Bound the number of distinct paper executions per client history.
pub const MAX_FILLS_PER_LEG: usize = 4096;

/// One execution in a pinned approval and client history. Time is Unix ns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairFill {
    pub order_id: u64,
    pub match_id: u64,
    pub qty: u64,
    pub ticks: u64,
    pub leaves: u64,
    pub timestamp_ns: u64,
    pub taker: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LegExposure {
    pub filled: u64,
    /// Unfilled approval quantity. Does not establish a working order.
    pub remaining: u64,
    /// Both amounts use scale 18. Quote is unsigned gross notional.
    pub signed_base_atoms: i128,
    pub quote_atoms: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairExposure {
    pub approval_id: (u128, u64),
    pub sequence: u64,
    pub spot: LegExposure,
    pub linear: LegExposure,
    /// This package only, before any settlement or portfolio netting.
    pub unmatched_base_atoms: i128,
}

#[derive(Clone, Default)]
pub(super) struct Fills {
    events: [Vec<PairFill>; 2],
    seen: BTreeSet<(usize, u64)>,
    totals: [LegExposure; 2],
}
fn index(role: Role) -> usize {
    usize::from(role == Role::Linear)
}

impl Fills {
    pub(super) fn started(&self) -> bool {
        !self.seen.is_empty()
    }

    pub(super) fn latest_ns(&self) -> Option<u64> {
        self.events
            .iter()
            .filter_map(|v| v.last().map(|e| e.timestamp_ns))
            .max()
    }
    pub(super) fn exposure(&self, a: &Approval, sequence: u64) -> Result<PairExposure> {
        let [mut spot, mut linear] = self.totals;
        let c = &a.request().package.change;
        spot.remaining = c
            .spot_lots_delta
            .unsigned_abs()
            .checked_sub(spot.filled)
            .ok_or(Risk::Conflict)?;
        linear.remaining = c
            .contracts_delta
            .unsigned_abs()
            .checked_sub(linear.filled)
            .ok_or(Risk::Conflict)?;
        let unmatched_base_atoms = spot
            .signed_base_atoms
            .checked_add(linear.signed_base_atoms)
            .ok_or(Risk::Overflow)?;
        Ok(PairExposure {
            approval_id: a.id(),
            sequence,
            spot,
            linear,
            unmatched_base_atoms,
        })
    }

    pub(super) fn has_order(&self, id: u64) -> bool {
        self.events
            .iter()
            .any(|v| v.first().is_some_and(|f| f.order_id == id))
    }
    // Only mutate a private candidate or an unpublished replay.
    fn apply(
        &mut self,
        a: &Approval,
        o: &Opening,
        p: &mut Progress,
        role: Role,
        f: PairFill,
        now: u64,
    ) -> Result<PairExposure> {
        let row = p.record(role).ok_or(Risk::Active)?;
        if row.acceptance.is_none() || row.consumption.approval() != a {
            return Err(Risk::Active.into());
        }
        let i = index(role);
        let events = &self.events[i];
        if f.qty == 0
            || f.order_id == 0
            || f.match_id == 0
            || events.first().is_some_and(|e| e.order_id != f.order_id)
            || self.events[1 - i]
                .first()
                .is_some_and(|e| e.order_id == f.order_id)
        {
            return Err(Risk::Identity.into());
        }
        let sec = f.timestamp_ns / 1_000_000_000;
        if now < p.at
            || sec < row.consumption.at
            || sec > now
            || events
                .last()
                .is_some_and(|e| e.timestamp_ns > f.timestamp_ns)
        {
            return Err(Risk::Time.into());
        }
        if events.len() >= MAX_FILLS_PER_LEG {
            return Err(Risk::Capacity.into());
        }
        if !self.seen.insert((i, f.match_id)) {
            return Err(Risk::Duplicate.into());
        }
        let ins = &row.consumption.instruction;
        if ins.leg.post_only && f.taker {
            return Err(Risk::Price.into());
        }
        extend_leg(
            &mut self.totals[i],
            a,
            o,
            role,
            ins.signed_quantity,
            ins.limit_ticks,
            f,
        )?;
        self.events[i].push(f);
        p.sequence = p.sequence.checked_add(1).ok_or(Risk::Overflow)?;
        p.at = now;
        self.exposure(a, p.sequence)
    }
}

pub(super) fn extend_leg(
    t: &mut LegExposure,
    a: &Approval,
    o: &Opening,
    role: Role,
    signed: i64,
    limit: u64,
    f: PairFill,
) -> Result<()> {
    let buy = signed > 0;
    if f.ticks == 0 || (buy && f.ticks > limit) || (!buy && f.ticks < limit) {
        return Err(Risk::Price.into());
    }
    let c = &a.request().package.change;
    let u = match role {
        Role::Spot => o.universe.spot.get(&c.asset),
        Role::Linear => o.universe.linear.get(&c.instrument_id).map(|s| &s.units),
    }
    .ok_or(Risk::Scope)?;
    t.filled = t.filled.checked_add(f.qty).ok_or(Risk::Overflow)?;
    if signed.unsigned_abs().checked_sub(t.filled) != Some(f.leaves) {
        return Err(Risk::Conflict.into());
    }
    let base = total_base(t.filled, *u).map_err(|_| Risk::Overflow)?;
    t.signed_base_atoms = if buy { base } else { -base };
    let value = exact_quote_atoms(f.qty, f.ticks, *u).map_err(|_| Risk::Overflow)?;
    t.quote_atoms = t.quote_atoms.checked_add(value).ok_or(Risk::Overflow)?;
    t.remaining = f.leaves;
    Ok(())
}

impl Issuer {
    pub fn recorded_fills(&self, role: Role, now: u64) -> Result<&[PairFill]> {
        Ok(&self.current(now)?.fills.events[index(role)])
    }
    pub fn exposure(&self, a: &Approval, now: u64) -> Result<PairExposure> {
        let s = self.current(now)?;
        if s.latest(now).is_none_or(|d| d.approval != *a) {
            return Err(Risk::Conflict.into());
        }
        s.fills.exposure(a, s.progress.sequence)
    }
    /// Trusted input only. Supply both complete, ordered, deduplicated histories.
    /// Preflight both suffixes before writing. Each fill is a separate durable event.
    pub fn reconcile_fills(
        &mut self,
        a: &Approval,
        spot: &[PairFill],
        linear: &[PairFill],
        now: u64,
    ) -> Result<PairExposure> {
        if self.current(now)?.config.checkpoint.limits.is_some() {
            return Err(Error::Binding);
        }
        self.sync_history(a, [spot, linear, &[]], now, 0)
    }
    pub(super) fn sync_history(
        &mut self,
        a: &Approval,
        [spot, linear, hedge]: [&[PairFill]; 3],
        now: u64,
        ns: u64,
    ) -> Result<PairExposure> {
        let s = self.current(now)?;
        if s.observed()? != a {
            return Err(Risk::Conflict.into());
        }
        let mut pending = Vec::new();
        for (role, all) in [(Role::Spot, spot), (Role::Linear, linear)] {
            if all.len() > MAX_FILLS_PER_LEG {
                return Err(Risk::Capacity.into());
            }
            let prior = &s.fills.events[index(role)];
            let tail = all.strip_prefix(prior.as_slice()).ok_or(Error::Diverged)?;
            if tail
                .windows(2)
                .any(|w| w[0].timestamp_ns > w[1].timestamp_ns)
            {
                return Err(Risk::Time.into());
            }
            if s.closed.is_some() && !tail.is_empty() {
                return Err(Error::Diverged);
            }
            pending.extend(tail.iter().map(|f| (Some(role), *f)));
        }
        if hedge.len() > MAX_FILLS_PER_LEG {
            return Err(Risk::Capacity.into());
        }
        let tail = hedge
            .strip_prefix(s.execution.fills.as_slice())
            .ok_or(Error::Diverged)?;
        pending.extend(tail.iter().map(|f| (None, *f)));
        if pending.is_empty() {
            return self.exposure(a, now);
        }
        // Stable ties preserve client order, then spot, linear and hedge.
        pending.sort_by_key(|(_, f)| f.timestamp_ns);
        let mut fills = s.fills.clone();
        let mut p = s.progress.clone();
        let mut exec = s.execution.clone();
        for &(role, f) in &pending {
            if let Some(role) = role {
                if exec.ack.as_ref().is_some_and(|v| v.order_id == f.order_id) {
                    return Err(Risk::Identity.into());
                }
                fills.apply(a, &s.config.opening, &mut p, role, f, now)?;
            } else {
                exec.add(s, f, ns)?;
            }
        }
        s.progress
            .sequence
            .checked_add(pending.len() as u64)
            .ok_or(Risk::Overflow)?;
        let mut state = self.state.take().ok_or(Error::Poisoned)?;
        for (role, f) in pending {
            let (c, r) = match role {
                Some(role) => state.apply_fill(role, f, now)?,
                None => state.apply_execution(super::execution::Step::Fill(f), ns)?,
            };
            self.files.append_encoded(&c, &r)?;
        }
        self.state = Some(state);
        self.exposure(a, now)
    }
}

impl Config {
    /// Last durable risk evidence only. This cannot attest source completeness.
    pub fn inspect_exposure(
        &self,
        path: impl AsRef<Path>,
        minimum: u64,
        a: &Approval,
        now: u64,
    ) -> Result<PairExposure> {
        self.load(path.as_ref(), minimum, false, false)?
            .exposure(a, now)
    }
}

impl State {
    fn apply_fill(&mut self, role: Role, f: PairFill, at: u64) -> Result<(Vec<u8>, Vec<u8>)> {
        let a = self.active()?.clone();
        if self
            .execution
            .ack
            .as_ref()
            .is_some_and(|v| v.order_id == f.order_id)
        {
            return Err(Risk::Identity.into());
        }
        let x = self
            .fills
            .apply(&a, &self.config.opening, &mut self.progress, role, f, at)?;
        if self.config.checkpoint.limits.is_some() {
            let net = x
                .unmatched_base_atoms
                .checked_add(self.execution.leg.signed_base_atoms)
                .ok_or(Risk::Overflow)?;
            self.watch.fill(net, f.timestamp_ns);
        }
        Ok(fill_wire::encode(&a, &self.progress, role, f, x))
    }
    pub(super) fn replay_fill(&mut self, c: &[u8], r: &[u8]) -> Result<()> {
        let (role, f, at) = fill_wire::decode(c)?;
        let (expected, receipt) = self.apply_fill(role, f, at)?;
        if expected != c || receipt != r {
            return Err(Error::Diverged);
        }
        Ok(())
    }
}

impl Fills {
    pub(super) fn verify_end(
        &self,
        role: Role,
        x: LegExposure,
        p: &Progress,
        end: super::LegEnd,
        ns: u64,
    ) -> Result<()> {
        use super::EndKind::*;
        let e = end;
        if e.digest == [0; 32] {
            return Err(Error::Binding);
        }
        let empty = e.order_id == 0 && e.cancelled == 0 && e.at_ns == 0 && x.filled == 0;
        let Some(row) = p.record(role) else {
            return if empty && e.kind == Unused && e.use_sequence == 0 {
                Ok(())
            } else {
                Err(Error::Binding)
            };
        };
        if e.use_sequence != row.consumption.sequence {
            return Err(Error::Binding);
        }
        if e.kind == Rejected && row.acceptance.is_none() && empty {
            return Ok(());
        }
        let last = self.events[index(role)].last();
        if row.acceptance.is_none()
            || e.order_id == 0
            || e.at_ns == 0
            || e.at_ns > ns
            || e.at_ns / super::hedge::SEC < row.consumption.at
            || last.is_some_and(|f| f.order_id != e.order_id || f.timestamp_ns > e.at_ns)
        {
            return Err(Error::Binding);
        }
        match e.kind {
            Filled
                if x.remaining == 0
                    && e.cancelled == 0
                    && last.is_some_and(|f| f.timestamp_ns == e.at_ns) =>
            {
                Ok(())
            }
            Cancelled | Disconnected if e.cancelled > 0 && e.cancelled == x.remaining => Ok(()),
            _ => Err(Risk::Conflict.into()),
        }
    }
}

//! Independent proof for one spent hedge. No balance transition.
use super::{
    EndKind, Error, HedgeRecord, HedgeUse, Issuer, LegEnd, LegExposure, MAX_FILLS_PER_LEG,
    PairFill, Result, Risk, Role, State, execution_wire, fills, hedge::SEC,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HedgeAck {
    pub order_id: u64,
    pub reference: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// Gross figures include executions only. No inventory or cash is released.
pub struct HedgeReceipt {
    pub used: HedgeUse,
    pub original_sequence: u64,
    pub sequence: u64,
    pub at_ns: u64,
    pub end: LegEnd,
    pub role: Role,
    pub leg: LegExposure,
    pub net_base_atoms: i128,
    pub gross_usd_atoms: u128,
    pub position_lots: u64,
    pub contracts: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HedgeHistory {
    pub ack: Option<HedgeAck>,
    pub fills: Vec<PairFill>,
    pub leg: LegExposure,
    pub receipt: Option<HedgeReceipt>,
    seen: BTreeSet<u64>,
}

pub(super) enum Step {
    Ack(HedgeAck),
    Fill(PairFill),
    End(LegEnd),
}

impl Issuer {
    pub fn hedge_history(&self, now: u64) -> Result<&HedgeHistory> {
        Ok(&self.current(now)?.execution)
    }
    /// Trusted evidence only. Use the locked adapter for paper execution.
    pub fn record_hedge(&mut self, u: &HedgeUse, ack: HedgeAck, ns: u64) -> Result<()> {
        self.execution_step(u, Step::Ack(ack), ns)
    }
    pub fn reconcile_hedge(&mut self, u: &HedgeUse, end: LegEnd, ns: u64) -> Result<HedgeReceipt> {
        self.execution_step(u, Step::End(end), ns)?;
        self.hedge_history(ns / SEC)?
            .receipt
            .clone()
            .ok_or(Error::Diverged)
    }
    fn execution_step(&mut self, u: &HedgeUse, step: Step, ns: u64) -> Result<()> {
        let s = self.current(ns / SEC)?;
        if s.spent()?.1 != u || ns < s.watch.last_ns {
            return Err(Error::Binding);
        }
        let e = &s.execution;
        let same = match &step {
            Step::Ack(v) => e.ack.as_ref().map(|x| x == v),
            Step::End(v) => e.receipt.as_ref().map(|x| x.end == *v),
            _ => return Err(Error::Binding),
        };
        if let Some(ok) = same {
            return if ok { Ok(()) } else { Err(Error::Diverged) };
        }
        let mut s = self.state.take().ok_or(Error::Poisoned)?;
        let (c, r) = match s.apply_execution(step, ns) {
            Ok(v) => v,
            Err(err) => {
                self.state = Some(s);
                return Err(err);
            }
        };
        self.files.append_encoded(&c, &r)?;
        self.state = Some(s);
        Ok(())
    }
}

impl HedgeHistory {
    pub(super) fn add(&mut self, s: &State, f: PairFill, ns: u64) -> Result<()> {
        let (h, u) = s.spent()?;
        let q = &h.approval.request;
        if self.receipt.is_some()
            || self.ack.as_ref().is_none_or(|v| v.order_id != f.order_id)
            || f.qty == 0
            || f.match_id == 0
            || f.timestamp_ns < u.at_ns
            || f.timestamp_ns > ns
            || self
                .fills
                .last()
                .is_some_and(|v| v.timestamp_ns > f.timestamp_ns)
            || self.fills.len() >= MAX_FILLS_PER_LEG
            || !self.seen.insert(f.match_id)
        {
            return Err(Error::Diverged);
        }
        fills::extend_leg(
            &mut self.leg,
            &h.approval.parent,
            &s.config.opening,
            q.role,
            q.signed_quantity,
            q.limit_ticks,
            f,
        )?;
        self.fills.push(f);
        Ok(())
    }
}

impl State {
    fn spent(&self) -> Result<(&HedgeRecord, &HedgeUse)> {
        let h = self.hedge.as_ref().ok_or(Error::Binding)?;
        let u = h.used.as_ref().ok_or(Error::Binding)?;
        if self.observed()? != &h.approval.parent
            || self.progress.record(h.approval.request.role).is_some()
        {
            return Err(Error::Binding);
        }
        Ok((h, u))
    }

    fn finish_hedge(&self, end: LegEnd, ns: u64, sequence: u64) -> Result<HedgeReceipt> {
        let (h, u) = self.spent()?;
        let pair = self.closed.as_ref().ok_or(Error::Binding)?;
        let q = &h.approval.request;
        let e = &self.execution;
        let mut x = e.leg;
        x.remaining = q
            .signed_quantity
            .unsigned_abs()
            .checked_sub(x.filled)
            .ok_or(Error::Binding)?;
        if self.watch.dirty
            || pair.unresolved_hedge.as_ref() != Some(u)
            || end.use_sequence != u.sequence
            || end.digest == [0; 32]
            || pair.ends.iter().any(|v| {
                v.digest == end.digest || (end.order_id != 0 && v.order_id == end.order_id)
            })
        {
            return Err(Error::Binding);
        }
        let last = e.fills.last();
        let valid = match (&e.ack, end.kind) {
            (None, EndKind::Rejected) => {
                last.is_none() && end.order_id == 0 && end.at_ns == 0 && end.cancelled == 0
            }
            (Some(v), kind)
                if v.order_id == end.order_id
                    && end.at_ns >= u.at_ns
                    && end.at_ns <= ns
                    && last.is_none_or(|f| f.timestamp_ns <= end.at_ns) =>
            {
                match kind {
                    EndKind::Filled => {
                        x.remaining == 0
                            && end.cancelled == 0
                            && last.is_some_and(|f| f.timestamp_ns == end.at_ns)
                    }
                    EndKind::Cancelled | EndKind::Disconnected => {
                        end.cancelled > 0 && end.cancelled == x.remaining
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        if !valid {
            return Err(Error::Binding);
        }
        let mut r = HedgeReceipt {
            used: u.clone(),
            original_sequence: pair.exposure.sequence,
            sequence,
            at_ns: ns,
            end,
            role: q.role,
            leg: x,
            net_base_atoms: pair
                .exposure
                .unmatched_base_atoms
                .checked_add(x.signed_base_atoms)
                .ok_or(Risk::Overflow)?,
            gross_usd_atoms: pair.gross_usd_atoms,
            position_lots: pair.position_lots,
            contracts: pair.contracts,
        };
        match q.role {
            Role::Linear => {
                let n = i128::from(x.filled) * i128::from(q.signed_quantity.signum());
                r.contracts =
                    i64::try_from(i128::from(r.contracts) + n).map_err(|_| Risk::Overflow)?;
            }
            Role::Spot => {
                let buy = q.signed_quantity > 0;
                r.position_lots = if buy {
                    r.position_lots.checked_add(x.filled)
                } else {
                    r.position_lots.checked_sub(x.filled)
                }
                .ok_or(Risk::Overflow)?;
                r.gross_usd_atoms = if buy {
                    r.gross_usd_atoms.checked_sub(x.quote_atoms)
                } else {
                    r.gross_usd_atoms.checked_add(x.quote_atoms)
                }
                .ok_or(Risk::Overflow)?;
            }
        }
        Ok(r)
    }

    pub(super) fn apply_execution(&mut self, step: Step, ns: u64) -> Result<(Vec<u8>, Vec<u8>)> {
        let (h, u) = self.spent()?;
        if self.execution.receipt.is_some()
            || ns / SEC < self.progress.at
            || ns < self.watch.last_ns
        {
            return Err(Error::Diverged);
        }
        let seq = self
            .progress
            .sequence
            .checked_add(1)
            .ok_or(Risk::Overflow)?;
        let cmd = execution_wire::command(self, h, u, &step, ns);
        match step {
            Step::Ack(v) => {
                if self.execution.ack.is_some()
                    || v.order_id == 0
                    || self.fills.has_order(v.order_id)
                    || v.reference.len() != 64
                    || !v
                        .reference
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                {
                    return Err(Error::Binding);
                }
                self.execution.leg.remaining = h.approval.request.signed_quantity.unsigned_abs();
                self.execution.ack = Some(v);
                self.watch.last_ns = ns;
            }
            Step::Fill(f) => {
                let before = self
                    .fills
                    .exposure(&h.approval.parent, seq)?
                    .unmatched_base_atoms;
                let mut e = std::mem::take(&mut self.execution);
                e.add(self, f, ns)?;
                self.watch.fill(
                    before
                        .checked_add(e.leg.signed_base_atoms)
                        .ok_or(Risk::Overflow)?,
                    f.timestamp_ns,
                );
                self.execution = e;
            }
            Step::End(v) => {
                let receipt = self.finish_hedge(v, ns, seq)?;
                self.execution.leg = receipt.leg;
                self.execution.receipt = Some(receipt);
                self.watch.last_ns = ns;
            }
        }
        self.progress.sequence = seq;
        self.progress.at = ns / SEC;
        Ok((
            cmd.clone(),
            execution_wire::receipt(cmd, &self.execution, seq),
        ))
    }

    pub(super) fn replay_execution(&mut self, c: &[u8], r: &[u8]) -> Result<()> {
        let (step, ns) = execution_wire::decode(c)?;
        let (command, receipt) = self.apply_execution(step, ns)?;
        if command != c || receipt != r {
            return Err(Error::Diverged);
        }
        Ok(())
    }
}

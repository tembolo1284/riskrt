use super::{
    Approval, Config, Decision, Error, Progress, Request, Result, Risk, Status, activity, wire,
};
use crate::approval::{MAX_APPROVAL_LIFETIME_SECONDS, valid_identifier};
use crate::collateral::{Action, Book, Event, Record, View};
use crate::math::inside_collar;

// Book is the sole balance owner. The index retains request tombstones.
pub(super) struct State {
    book: Book,
    pub(super) execution: super::HedgeHistory,
    pub(super) closed: Option<super::TerminalReceipt>,
    pub(super) progress: Progress,
    pub(super) config: Config,
    pub(super) fills: super::fills::Fills,
    pub(super) watch: super::watch::Watch,
    pub(super) hedge: Option<super::HedgeRecord>,
    issued: Vec<Approval>,
}
impl State {
    pub fn new(book: Book, c: &Config) -> Self {
        Self {
            progress: Progress::new(book.view().at),
            book,
            execution: Default::default(),
            closed: None,
            config: c.clone(),
            fills: Default::default(),
            watch: Default::default(),
            hedge: None,
            issued: Vec::new(),
        }
    }
    pub fn view(&self) -> &View {
        self.book.view()
    }
    fn check(&self, r: &Request, now: u64) -> Result<()> {
        if r.version != 1 || r.policy_version != self.config.policy_version {
            return Err(Risk::Version.into());
        }
        if r.history != self.config.checkpoint.history {
            return Err(Error::Binding);
        }
        let p = &r.package;
        if self
            .config
            .checkpoint
            .limits
            .is_some_and(|l| l.asset != p.change.asset)
        {
            return Err(Error::Binding);
        }
        let (s, l) = (&r.spot, &r.linear);
        if ![
            &p.id,
            &r.proposal_id,
            &s.leg_id,
            &l.leg_id,
            &s.client_order_id,
            &l.client_order_id,
        ]
        .iter()
        .all(|v| valid_identifier(v))
            || r.proposal_digest == [0; 32]
            || s.leg_id == l.leg_id
            || s.client_order_id == l.client_order_id
        {
            return Err(Risk::Identity.into());
        }
        for a in &self.issued {
            let old = a.request();
            if old.package.id == p.id
                || old.proposal_id == r.proposal_id
                || old.proposal_digest == r.proposal_digest
                || [&old.spot, &old.linear].iter().any(|x| {
                    x.client_order_id == s.client_order_id || x.client_order_id == l.client_order_id
                })
            {
                return Err(Risk::Duplicate.into());
            }
        }
        let ttl = r
            .requested_expires_at
            .checked_sub(r.proposed_at)
            .ok_or(Risk::Time)?;
        if r.proposed_at == 0
            || r.proposed_at > now
            || now >= r.requested_expires_at
            || ttl > MAX_APPROVAL_LIFETIME_SECONDS
        {
            return Err(Risk::Time.into());
        }
        let o = &self.config.opening;
        let mark = o
            .snapshot
            .linear
            .get(&p.change.instrument_id)
            .ok_or(Risk::Scope)?
            .mark
            .mark_ticks;
        let ticks = r.linear_limit_ticks;
        // No reserve for derivative entry slippage in this paper model.
        if ticks == 0
            || !inside_collar(ticks, mark, o.collar_bps)
            || (p.change.contracts_delta < 0 && ticks < mark)
            || (p.change.contracts_delta > 0 && ticks > mark)
        {
            return Err(Risk::Price.into());
        }
        Ok(())
    }
    pub fn apply(&mut self, r: &Request, action: Action, at: u64) -> Result<Record> {
        if at < self.progress.at {
            return Err(Risk::Time.into());
        }
        if matches!(action, Action::ReleaseUnsent(_)) && self.progress.used() {
            return Err(Risk::Active.into());
        }
        let next = self
            .progress
            .sequence
            .checked_add(1)
            .ok_or(Risk::Overflow)?;
        let issue = action == Action::Reserve;
        if issue {
            self.check(r, at)?
        } else if self.issued.last().map(Approval::request) != Some(r) {
            return Err(Risk::Conflict.into());
        }
        let event = Event {
            sequence: self.view().sequence.checked_add(1).ok_or(Risk::Overflow)?,
            at,
            package: r.package.clone(),
            action,
        };
        let row = self.book.apply(event)?.clone();
        self.progress.sequence = next;
        self.progress.at = at;
        if issue {
            self.issued.push(Approval {
                request: r.clone(),
                reservation: row.clone(),
            })
        }
        Ok(row)
    }
    // With one active package, its only possible successor is its closure.
    fn successor(&self, a: &Approval) -> Option<&Record> {
        self.book.records().get(a.id().1 as usize)
    }
    pub fn terminal(&self, a: &Approval) -> Result<Option<&Record>> {
        if !self.issued.contains(a) {
            return Err(Risk::Conflict.into());
        }
        Ok(self.successor(a))
    }
    fn decision(&self, a: &Approval, now: u64) -> Decision {
        let status = match self.successor(a) {
            Some(row) if row.after.active.is_some() => Status::Frozen,
            Some(_) => Status::Released,
            None if now >= a.expires_at() => Status::ExpiredHeld,
            None => Status::Reserved,
        };
        Decision {
            approval: a.clone(),
            status,
        }
    }
    pub fn latest(&self, now: u64) -> Option<Decision> {
        self.issued.last().map(|a| self.decision(a, now))
    }
    pub fn lookup(&self, id: &str, now: u64) -> Option<Decision> {
        self.issued
            .iter()
            .find(|a| a.request.package.id == id)
            .map(|a| self.decision(a, now))
    }
    pub(super) fn active(&self) -> Result<&Approval> {
        let hold = self.view().active.as_ref().ok_or(Risk::Conflict)?;
        if hold.frozen {
            return Err(Risk::Frozen.into());
        }
        self.issued.last().ok_or(Error::Diverged)
    }
    pub(super) fn prior_release(&self, id: &str) -> bool {
        self.book
            .records()
            .iter()
            .any(|row| matches!(&row.event.action,Action::ReleaseUnsent(p) if p==id))
    }
    pub fn replay(&mut self, c: &[u8], receipt: &[u8]) -> Result<()> {
        if c.starts_with(b"R10X") {
            return self.replay_execution(c, receipt);
        }
        if c.starts_with(b"R10T") {
            return self.replay_terminal(c, receipt);
        }
        if c.starts_with(super::hedge_wire::TAG) {
            return self.replay_hedge(c, receipt);
        }
        if c.starts_with(super::watch_wire::TAG) {
            return self.replay_sample(c, receipt);
        }
        if c.starts_with(super::fill_wire::TAG) {
            return self.replay_fill(c, receipt);
        }
        if c.starts_with(activity::TAG) {
            return self.replay_leg(c, receipt);
        }
        let (r, event) = wire::decode(c, &self.config.opening)?;
        let row = self.apply(&r, event.action, event.at)?;
        let (expected, result) = activity::package(&r, &row, &self.progress);
        if expected != c || result != receipt {
            return Err(Error::Diverged);
        }
        Ok(())
    }
}

use super::super::codec::{self, put, take, text};
use super::{EndKind, HedgeUse, LegEnd, Role, TerminalReceipt, hedge::SEC};
use crate::ledger::exact_quote_atoms;

impl State {
    // Continue timer observations of a sealed residual without reopening execution.
    pub(super) fn observed(&self) -> Result<&Approval> {
        if self.closed.is_some() && self.view().active.is_some() {
            return self.issued.last().ok_or(Error::Diverged);
        }
        self.active()
    }

    pub(super) fn close(&mut self, ends: [LegEnd; 2], ns: u64) -> Result<(Vec<u8>, Vec<u8>)> {
        let a = self.active()?.clone();
        let p = &self.progress;
        if self.closed.is_some()
            || !p.used()
            || ns / SEC < p.at
            || ns < self.watch.last_ns
            || self.watch.dirty
            || self.view() != &a.reservation().after
        {
            return Err(Risk::Active.into());
        }
        let [s, l] = ends;
        if s.digest == l.digest || (s.order_id != 0 && s.order_id == l.order_id) {
            return Err(Risk::Identity.into());
        }
        let seq = p.sequence.checked_add(1).ok_or(Risk::Overflow)?;
        let x = self.fills.exposure(&a, seq)?;
        self.fills.verify_end(Role::Spot, x.spot, p, s, ns)?;
        self.fills.verify_end(Role::Linear, x.linear, p, l, ns)?;
        let unresolved = self.hedge.as_ref().and_then(|h| h.used.clone());
        let o = &self.config.opening;
        let c = &a.request().package.change;
        let spot = o.snapshot.spot.get(&c.asset).ok_or(Risk::Scope)?;
        let linear = o.snapshot.linear.get(&c.instrument_id).ok_or(Risk::Scope)?;
        let buy = c.spot_lots_delta > 0;
        let (lots, quote) = (x.spot.filled, x.spot.quote_atoms);
        let gross = if buy {
            o.total_usd_atoms.checked_sub(quote)
        } else {
            o.total_usd_atoms.checked_add(quote)
        }
        .ok_or(Risk::Overflow)?;
        let position = if buy {
            spot.position_lots.checked_add(lots)
        } else {
            spot.position_lots.checked_sub(lots)
        }
        .ok_or(Risk::Overflow)?;
        let delta = i128::from(x.linear.filled) * i128::from(c.contracts_delta.signum());
        let contracts = i64::try_from(i128::from(linear.position.contracts) + delta)
            .map_err(|_| Risk::Overflow)?;

        // Only zero fills permit the whole hold to be returned. For clean matched
        // fills keep executed principal, price improvement, fees and collateral.
        let empty = !self.fills.started() && unresolved.is_none();
        let matched = !empty
            && unresolved.is_none()
            && x.unmatched_base_atoms == 0
            && self.config.checkpoint.limits.is_none_or(|limits| {
                self.watch.last.is_some_and(|v| {
                    !v.escalated()
                        && v.sequence == p.sequence
                        && v.net_base_atoms == 0
                        && v.mark.is_some_and(|m| {
                            ns.checked_sub(m.at_ns)
                                .is_some_and(|age| age < limits.max_mark_age_ns)
                        })
                })
            });
        let mut cash = 0;
        let mut inventory = 0;
        if matched && s.cancelled > 0 {
            if buy {
                cash = exact_quote_atoms(
                    s.cancelled,
                    a.request().package.spot_limit_ticks,
                    spot.units,
                )
                .map_err(|_| Risk::Overflow)?;
            } else {
                inventory = s.cancelled
            }
        }
        let hold = self.view().active.as_ref().ok_or(Error::Binding)?;
        if (buy && cash.checked_add(quote).ok_or(Risk::Overflow)? > hold.purchase_atoms)
            || (!buy && inventory.checked_add(lots).ok_or(Risk::Overflow)? > hold.sell_lots)
        {
            return Err(Risk::InsufficientCash.into());
        }

        let mut cmd = b"R10T".to_vec();
        put!(cmd, ns);
        for v in ends {
            cmd.push(v.kind as u8);
            put!(cmd, v.use_sequence, v.order_id, v.cancelled, v.at_ns);
            cmd.extend(v.digest);
        }
        cmd.extend(activity::package(a.request(), a.reservation(), p).1);
        if let Some(HedgeUse {
            approval_id,
            sequence,
            at_ns,
            attempt_id,
        }) = &unresolved
        {
            cmd.push(1);
            put!(cmd, approval_id.0, approval_id.1, *sequence, *at_ns);
            text(&mut cmd, attempt_id);
        } else {
            cmd.push(0)
        }
        let mut receipt = cmd.clone();
        put!(
            receipt,
            seq,
            gross,
            position,
            contracts,
            x.unmatched_base_atoms
        );
        for leg in [x.spot, x.linear] {
            put!(
                receipt,
                leg.filled,
                leg.remaining,
                leg.signed_base_atoms,
                leg.quote_atoms
            );
        }
        let balances = self.book.close_pair(ns / SEC, empty, cash, inventory)?;
        codec::balances(&mut receipt, &balances.after);
        self.closed = Some(TerminalReceipt {
            ends,
            exposure: x,
            at_ns: ns,
            gross_usd_atoms: gross,
            position_lots: position,
            contracts,
            unresolved_hedge: unresolved,
            balances,
        });
        self.progress.sequence = seq;
        self.progress.at = ns / SEC;
        self.watch.last_ns = ns;
        Ok((cmd, receipt))
    }

    fn replay_terminal(&mut self, c: &[u8], r: &[u8]) -> Result<()> {
        let mut b = c.strip_prefix(b"R10T").ok_or(Error::InvalidRecord)?;
        let ns = u64::from_le_bytes(take(&mut b)?);
        let mut leg = || -> Result<LegEnd> {
            let kind = match take(&mut b)? {
                [0] => EndKind::Unused,
                [1] => EndKind::Rejected,
                [2] => EndKind::Filled,
                [3] => EndKind::Cancelled,
                [4] => EndKind::Disconnected,
                _ => return Err(Error::InvalidRecord),
            };
            Ok(LegEnd {
                kind,
                use_sequence: u64::from_le_bytes(take(&mut b)?),
                order_id: u64::from_le_bytes(take(&mut b)?),
                cancelled: u64::from_le_bytes(take(&mut b)?),
                at_ns: u64::from_le_bytes(take(&mut b)?),
                digest: take(&mut b)?,
            })
        };
        let (cmd, receipt) = self.close([leg()?, leg()?], ns)?;
        if cmd != c || receipt != r {
            return Err(Error::Diverged);
        }
        Ok(())
    }
}

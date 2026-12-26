use super::{
    Approval, Config, Decision, Error, Progress, Request, Result, Risk, Status, activity, wire,
};
use crate::approval::{MAX_APPROVAL_LIFETIME_SECONDS, valid_identifier};
use crate::collateral::{Action, Book, Event, Record, View};
use crate::math::inside_collar;

// Book is the sole balance owner. The index retains request tombstones.
pub(super) struct State {
    book: Book,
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
            Some(row) if row.event.action == Action::Freeze => Status::Frozen,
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

//! One managed paper pair. No network calls or automatic resubmission.
mod binding;
mod evidence;
mod execution;
pub use binding::{Channel, Route, client_id, hedge_client_id};
use evidence::Evidence;
use execution::{Locked, nanos};
use pauli_planck::{PaperPlan, PlanckError};
use riskrt_crypto::collateral::{
    Record,
    durable::{self, packages::*},
};
use std::{
    fmt,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub enum Error {
    Risk(durable::Error),
    Pauli(PlanckError),
    Route,
    Order,
    Evidence,
    Unresolved,
    Clock,
}
pub type Result<T> = std::result::Result<T, Error>;
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "paper pair {self:?}")
    }
}
impl std::error::Error for Error {}
impl From<durable::Error> for Error {
    fn from(e: durable::Error) -> Self {
        Self::Risk(e)
    }
}
impl From<PlanckError> for Error {
    fn from(e: PlanckError) -> Self {
        Self::Pauli(e)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Pauli(e.into())
    }
}

fn now() -> Result<u64> {
    crate::gate::unix_millis().map_err(|_| Error::Clock)
}
fn deadline(a: &Approval) -> Result<u64> {
    a.expires_at().checked_mul(1000).ok_or(Error::Clock)
}

/// Use a fresh risk history and two independently registered Pauli clients.
/// The caller is responsible for provenance of the opening, route and journals.
pub struct Desk {
    config: Config,
    route: Route,
    request: Request,
    root: PathBuf,
    extra: Option<std::num::NonZeroU16>,
}

impl Desk {
    pub fn new(c: Config, route: Route, request: Request, root: &Path) -> Result<Self> {
        Self::open(c, route, request, root, None)
    }
    /// New histories only. Allocate an independent Pauli client for the hedge.
    pub fn new_with_hedge(
        c: Config,
        route: Route,
        request: Request,
        root: &Path,
        client: std::num::NonZeroU16,
    ) -> Result<Self> {
        Self::open(c, route, request, root, Some(client))
    }
    fn open(
        c: Config,
        route: Route,
        request: Request,
        root: &Path,
        extra: Option<std::num::NonZeroU16>,
    ) -> Result<Self> {
        if !std::fs::symlink_metadata(root)?.is_dir() {
            return Err(Error::Route);
        }
        Ok(Self {
            config: route.bind(c, extra)?,
            extra,
            route,
            request,
            root: root.canonicalize()?,
        })
    }
    pub fn create(&self, path: &Path) -> Result<Book<'_>> {
        let _locks = self.audit(&Progress {
            sequence: 0,
            at: 0,
            spot: None,
            linear: None,
        })?;
        Ok(Book {
            desk: self,
            issuer: self.config.create(path)?,
        })
    }
    pub fn recover(&self, path: &Path, floor: u64) -> Result<Book<'_>> {
        let book = Book {
            desk: self,
            issuer: self.config.recover(path, floor)?,
        };
        book.check()?;
        Ok(book)
    }
    pub fn retained_sequence(&self) -> Result<u64> {
        Ok(self.config.retained_sequence()?)
    }
    /// Risk-only diagnostics remain available when venue evidence is unusable.
    pub fn inspect(&self, path: &Path, floor: u64) -> Result<Snapshot> {
        Ok(self.config.inspect(path, floor, now()? / 1000)?)
    }
    /// Last durable risk view, even when source journals are unavailable.
    pub fn inspect_exposure(&self, path: &Path, floor: u64, a: &Approval) -> Result<PairExposure> {
        Ok(self
            .config
            .inspect_exposure(path, floor, a, now()? / 1000)?)
    }
    pub fn freeze(&self, path: &Path, floor: u64, a: &Approval) -> Result<Record> {
        Ok(self.config.recover(path, floor)?.freeze(a, now()? / 1000)?)
    }
    fn audit(&self, p: &Progress) -> Result<[Evidence; 2]> {
        let s = Evidence::read(self, Role::Spot, p.spot.as_ref())?;
        let l = Evidence::read(self, Role::Linear, p.linear.as_ref())?;
        if s.order_id.is_some() && s.order_id == l.order_id {
            return Err(Error::Evidence);
        }
        Ok([s, l])
    }
}

pub struct Book<'a> {
    desk: &'a Desk,
    issuer: Issuer,
}
fn index(role: Role) -> usize {
    match role {
        Role::Spot => 0,
        Role::Linear => 1,
    }
}

impl Book<'_> {
    pub fn progress(&self) -> Result<Progress> {
        Ok(self.issuer.progress(now()? / 1000)?)
    }
    pub fn snapshot(&self) -> Result<Snapshot> {
        if self.issuer.terminal_receipt(now()? / 1000)?.is_some() {
            let _locks = self.check()?;
            return Ok(self.issuer.snapshot(now()? / 1000)?);
        }
        Ok(self.issuer.snapshot(now()? / 1000)?)
    }

    fn check(&self) -> Result<Locked> {
        if self
            .issuer
            .snapshot(now()? / 1000)?
            .latest
            .is_some_and(|d| d.approval.request() != &self.desk.request)
        {
            return Err(Error::Order);
        }
        let locks = self.desk.audit(&self.progress()?)?;
        let at = now()? / 1000;
        for role in [Role::Spot, Role::Linear] {
            if !locks[index(role)]
                .fills
                .starts_with(self.issuer.recorded_fills(role, at)?)
            {
                return Err(Error::Evidence);
            }
        }
        if let Some(old) = self.issuer.terminal_receipt(at)? {
            for (i, e) in locks.iter().enumerate() {
                if e.end != Some(old.ends[i]) {
                    return Err(Error::Evidence);
                }
            }
        }
        self.lock_hedge(locks, at)
    }

    /// Close the two original orders under both Pauli locks. Never sends or posts.
    pub fn reconcile_terminal(&mut self, a: &Approval) -> Result<TerminalReceipt> {
        let (locks, ns) = self.complete_inputs()?;
        let ends = [
            locks.pair[0].end.ok_or(Error::Unresolved)?,
            locks.pair[1].end.ok_or(Error::Unresolved)?,
        ];
        Ok(self.issuer.reconcile_terminal(a, ends, ns)?)
    }
    pub fn terminal_receipt(&self) -> Result<Option<TerminalReceipt>> {
        let _locks = self.check()?;
        Ok(self.issuer.terminal_receipt(now()? / 1000)?)
    }

    fn hedge_inputs(&self) -> Result<(Locked, u64)> {
        let pair = self.complete_inputs()?;
        if pair.0.pair.iter().any(|e| e.blocked) {
            return Err(Error::Evidence);
        }
        Ok(pair)
    }

    fn complete_inputs(&self) -> Result<(Locked, u64)> {
        let locks = self.check()?;
        let ns = nanos()?;
        for role in [Role::Spot, Role::Linear] {
            if self.issuer.recorded_fills(role, ns / 1_000_000_000)?
                != locks.pair[index(role)].fills
            {
                return Err(Error::Evidence);
            }
        }
        if let Some(h) = &locks.hedge {
            let known = self.issuer.hedge_history(ns / 1_000_000_000)?;
            if known.fills != h.fills || known.ack.is_some() != h.reference.is_some() {
                return Err(Error::Unresolved);
            }
        }
        Ok((locks, ns))
    }
    /// Independent paper decision. Both complete source histories stay locked.
    pub fn approve_hedge(&mut self, a: &Approval, q: &HedgeRequest) -> Result<HedgeApproval> {
        let (_locks, ns) = self.hedge_inputs()?;
        Ok(self.issuer.approve_hedge(a, q, ns)?)
    }
    /// Spend a risk decision only. Never prepares a transport plan.
    pub fn consume_hedge(
        &mut self,
        h: &HedgeApproval,
        q: &HedgeRequest,
        attempt: &str,
    ) -> Result<HedgeUse> {
        if self.desk.extra.is_some() {
            return Err(Error::Route);
        }
        let (_locks, ns) = self.hedge_inputs()?;
        Ok(self.issuer.consume_hedge(h, q, attempt, ns)?)
    }
    /// Historical diagnostics. Callers cannot infer an execution outcome.
    pub fn hedge_record(&self) -> Result<Option<HedgeRecord>> {
        Ok(self.issuer.hedge_record(now()? / 1000)?)
    }

    /// Poll pinned post-fill limits under both Pauli journal locks.
    pub fn monitor(&mut self, a: &Approval, mark: Option<SpotMark>) -> Result<ExposureReview> {
        let locks = self.check()?;
        let ns = nanos()?;
        Ok(self.issuer.monitor_all(
            a,
            [
                &locks.pair[0].fills,
                &locks.pair[1].fills,
                locks.hedge.as_ref().map_or(&[], |e| e.fills.as_slice()),
            ],
            mark,
            ns,
        )?)
    }

    /// Last durable observation only. Poll monitor again for a fresh reading.
    pub fn last_review(&self) -> Result<Option<ExposureReview>> {
        Ok(self.issuer.last_review(now()? / 1000)?)
    }

    /// Compare both locked histories and record new paper evidence only.
    pub fn sync_fills(&mut self, a: &Approval) -> Result<PairExposure> {
        let locks = self.check()?;
        Ok(self.issuer.reconcile_fills(
            a,
            &locks.pair[0].fills,
            &locks.pair[1].fills,
            now()? / 1000,
        )?)
    }

    pub fn issue(&mut self) -> Result<Decision> {
        let _locks = self.check()?;
        Ok(self.issuer.issue(&self.desk.request, now()? / 1000)?)
    }

    /// Only a verified never-sent pair may use the existing release path.
    pub fn release_unsent(&mut self, a: &Approval, proof: &str) -> Result<Record> {
        let _locks = self.check()?;
        Ok(self.issuer.release_unsent(a, proof, now()? / 1000)?)
    }

    /// Consume before exposing a single unapproved Pauli plan. If a result is
    /// lost, inspect and reconcile. There is deliberately no way to reprint it.
    pub fn consume(&mut self, a: &Approval, role: Role, lifetime_ms: u64) -> Result<PaperPlan> {
        let locks = self.check()?;
        if locks.pair.iter().any(|e| e.blocked || !e.fills.is_empty()) {
            return Err(Error::Evidence);
        }
        let e = &locks.pair[index(role)];
        let plan = PaperPlan::prepare(&e.orders, &e.reports, 1, lifetime_ms)?;
        let end = deadline(a)?;
        let at = now()?;
        if plan.expires_ms() > end || at >= plan.expires_ms() {
            return Err(Error::Clock);
        }
        self.issuer
            .consume(a, &a.instruction(role), plan.digest(), at / 1000)?;
        let after = now().map_err(|_| Error::Unresolved)?;
        if after < at || after >= plan.expires_ms() {
            return Err(Error::Unresolved);
        }
        Ok(plan)
    }

    /// Revalidate both histories even for exact duplicate delivery.
    pub fn record(&mut self, role: Role) -> Result<Acceptance> {
        let locks = self.check()?;
        let reference = locks.pair[index(role)]
            .reference
            .as_deref()
            .ok_or(Error::Unresolved)?;
        let progress = self.progress()?;
        let used = &progress.record(role).ok_or(Error::Unresolved)?.consumption;
        Ok(self
            .issuer
            .record_paper_acceptance(used, reference, now()? / 1000)?)
    }
}

impl Book<'_> {
    /// Preserve the separate package history, including any frozen collateral.
    pub fn paired_risk(&self) -> Result<riskrt_crypto::ledger::durable::paper::portfolio::Paired> {
        use riskrt_crypto::ledger::durable::paper::portfolio::Paired;
        let (_locks, ns) = self.complete_inputs()?;
        Ok(Paired::read(&self.issuer, ns / 1_000_000_000)?)
    }
}

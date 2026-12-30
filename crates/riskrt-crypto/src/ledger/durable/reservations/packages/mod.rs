//! Local paper decisions for a spot and linear pair. No send authority.
//! Use one reconciled opening per history and a trusted clock in Unix seconds.
mod activity;
mod consume;
mod execution;
mod execution_wire;
pub use execution::{HedgeAck, HedgeHistory, HedgeReceipt};
pub mod fees;
mod fill_wire;
mod fills;
mod hedge;
mod hedge_risk;
mod hedge_wire;
pub use hedge::{HedgeApproval, HedgeRecord, HedgeRequest, HedgeUse};
mod legs;
pub use fills::{LegExposure, MAX_FILLS_PER_LEG, PairExposure, PairFill};
mod state;
pub use legs::{Acceptance, Consumption, Instruction, LegRecord, Product, Progress, Role};
mod watch;
mod watch_wire;
mod wire;
use super::{
    Checkpoint, Error, Files, Result,
    files::Domain,
    prepare,
    stream::{self, Stream},
};
use crate::collateral::{Action, Error as Risk, Opening, Package, Record, View};
use state::State;
use std::path::Path;
pub use watch::{Alerts, ExposureLimits, ExposureReview, SpotMark};

#[derive(Clone, Debug)]
pub struct Config {
    pub opening: Opening,
    pub capacity: usize,
    pub policy_version: u64,
    pub checkpoint: Checkpoint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leg {
    pub leg_id: String,
    pub client_order_id: String,
    pub post_only: bool,
}

/// Two USD limit instructions. The package carries signed quantities,
/// products, account scope, market versions and the spot limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub version: u16,
    pub history: u128,
    pub policy_version: u64,
    pub proposal_id: String,
    /// Opaque binding supplied by the trusted adapter. No authentication here.
    pub proposal_digest: [u8; 32],
    pub proposed_at: u64,
    pub requested_expires_at: u64,
    pub package: Package,
    pub linear_limit_ticks: u64,
    pub spot: Leg,
    pub linear: Leg,
}

/// Immutable historical receipt. Always consult current status separately.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    request: Request,
    reservation: Record,
}
impl Approval {
    pub fn id(&self) -> (u128, u64) {
        (self.request.history, self.reservation.event.sequence)
    }
    pub fn request(&self) -> &Request {
        &self.request
    }
    pub fn reservation(&self) -> &Record {
        &self.reservation
    }
    pub fn expires_at(&self) -> u64 {
        self.request
            .requested_expires_at
            .min(self.reservation.after.valid_until)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Reserved,
    ExpiredHeld,
    Frozen,
    Released,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub approval: Approval,
    pub status: Status,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub balances: View,
    pub latest: Option<Decision>,
}

pub(super) fn retained(root: &Path, h: &[u8], create: bool, write: bool) -> Result<Stream> {
    Stream::open(root.join("checkpoints.bin"), b"R9AK0001", h, create, write)
}
impl Config {
    /// Separate an adapter's three package streams from legacy paper books.
    /// A pin binds configuration. It does not authenticate external evidence.
    pub fn with_adapter_pin(mut self, pin: [u8; 32]) -> Result<Self> {
        if pin == [0; 32] || self.checkpoint.package_pin.is_some() {
            return Err(Error::Binding);
        }
        self.checkpoint.package_pin = Some(pin);
        Ok(self)
    }

    fn initial(&self) -> Result<(State, Vec<u8>)> {
        if self.policy_version == 0 {
            return Err(Error::Binding);
        }
        let (book, mut header) = prepare(&self.opening, self.capacity, Some(&self.checkpoint))?;
        header.extend_from_slice(&self.policy_version.to_le_bytes());
        if let Some(pin) = self.checkpoint.package_pin {
            header.extend_from_slice(b"R9P1");
            header.extend_from_slice(&pin);
        }
        self.validate_watch()?;
        if let Some(l) = self.checkpoint.limits {
            watch_wire::pin(&mut header, l)
        }
        if let Some(bps) = self.checkpoint.hedge_bps {
            if self.checkpoint.limits.is_none() || bps > self.opening.collar_bps {
                return Err(Error::Binding);
            }
            header.extend(b"R10H");
            header.extend(bps.to_le_bytes());
        }
        Ok((State::new(book, self), header))
    }
    fn load(&self, path: &Path, minimum: u64, create: bool, write: bool) -> Result<Issuer> {
        let (mut state, header) = self.initial()?;
        let mut files = Files::open(
            path,
            &header,
            create,
            write,
            Domain::Packages(&self.checkpoint),
        )?;
        if !create {
            while let Some((c, r)) = files.next()? {
                state.replay(&c, &r)?;
            }
        }
        if state.progress.sequence < minimum {
            return Err(Error::Rollback);
        }
        files.check(true)?;
        Ok(Issuer {
            files,
            state: Some(state),
        })
    }
    pub fn create(&self, path: impl AsRef<Path>) -> Result<Issuer> {
        self.load(path.as_ref(), 0, true, true)
    }
    pub fn recover(&self, path: impl AsRef<Path>, minimum: u64) -> Result<Issuer> {
        self.load(path.as_ref(), minimum, false, true)
    }
    pub fn inspect(&self, path: impl AsRef<Path>, minimum: u64, now: u64) -> Result<Snapshot> {
        self.load(path.as_ref(), minimum, false, false)?
            .snapshot(now)
    }
    /// Validate the independent copy without granting access to balances.
    pub fn retained_sequence(&self) -> Result<u64> {
        let (mut state, h) = self.initial()?;
        let root = stream::target(&self.checkpoint.directory, false)?;
        let mut log = retained(&root, &h, false, false)?;
        while let Some(row) = log.read(b'K')? {
            let (size, r) = row.split_first_chunk::<4>().ok_or(Error::InvalidRecord)?;
            let c = r
                .get(..u32::from_le_bytes(*size) as usize)
                .ok_or(Error::InvalidRecord)?;
            state.replay(c, r)?;
        }
        log.check(false)?;
        Ok(state.progress.sequence)
    }
}

/// Exclusive owner. Discard the handle after any storage failure.
pub struct Issuer {
    files: Files,
    state: Option<State>,
}
impl Issuer {
    fn current(&self, now: u64) -> Result<&State> {
        let s = self.state.as_ref().ok_or(Error::Poisoned)?;
        self.files.check(false)?;
        if now < s.progress.at {
            return Err(Risk::Time.into());
        }
        Ok(s)
    }
    pub fn snapshot(&self, now: u64) -> Result<Snapshot> {
        let s = self.current(now)?;
        Ok(Snapshot {
            balances: s.view().clone(),
            latest: s.latest(now),
        })
    }
    pub fn lookup(&self, id: &str, now: u64) -> Result<Option<Decision>> {
        Ok(self.current(now)?.lookup(id, now))
    }
    /// Exact retries recover the original receipt with current status.
    pub fn issue(&mut self, r: &Request, now: u64) -> Result<Decision> {
        if let Some(old) = self.lookup(&r.package.id, now)? {
            if old.approval.request() != r {
                return Err(Risk::Conflict.into());
            }
            return Ok(old);
        }
        let row = self.commit(r, Action::Reserve, now)?;
        Ok(Decision {
            approval: Approval {
                request: r.clone(),
                reservation: row,
            },
            status: Status::Reserved,
        })
    }
    pub fn freeze(&mut self, a: &Approval, now: u64) -> Result<Record> {
        self.finish(a, Action::Freeze, now)
    }
    /// Caller must independently establish that neither leg was transmitted.
    pub fn release_unsent(&mut self, a: &Approval, proof: &str, now: u64) -> Result<Record> {
        self.finish(a, Action::ReleaseUnsent(proof.to_owned()), now)
    }
    fn finish(&mut self, a: &Approval, action: Action, now: u64) -> Result<Record> {
        let s = self.current(now)?;
        if let Some(row) = s.terminal(a)? {
            if row.event.action == action {
                return Ok(row.clone());
            }
            return Err(if row.event.action == Action::Freeze {
                Risk::Frozen
            } else {
                Risk::Conflict
            }
            .into());
        }
        self.commit(a.request(), action, now)
    }
    fn commit(&mut self, r: &Request, action: Action, now: u64) -> Result<Record> {
        // Semantic refusals leave the book usable. Ambiguous writes poison it.
        let mut s = self.state.take().ok_or(Error::Poisoned)?;
        self.files.check(false)?;
        let row = match s.apply(r, action, now) {
            Err(e) => {
                self.state = Some(s);
                return Err(e);
            }
            Ok(row) => row,
        };
        let (c, receipt) = activity::package(r, &row, &s.progress);
        self.files.append_encoded(&c, &receipt)?;
        self.state = Some(s);
        Ok(row)
    }
}

/// Terminal evidence is scoped to one order and its durable use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EndKind {
    Unused = 0,
    Rejected = 1,
    Filled = 2,
    Cancelled = 3,
    Disconnected = 4,
}

/// Trusted terminal evidence in native units. The digest binds the source history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegEnd {
    pub kind: EndKind,
    pub use_sequence: u64,
    pub order_id: u64,
    pub cancelled: u64,
    pub at_ns: u64,
    pub digest: [u8; 32],
}

/// Reconciled original executions. The gross figures exclude fees, P&L and settlement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalReceipt {
    pub ends: [LegEnd; 2],
    pub exposure: PairExposure,
    pub at_ns: u64,
    pub gross_usd_atoms: u128,
    pub position_lots: u64,
    pub contracts: i64,
    pub unresolved_hedge: Option<HedgeUse>,
    pub balances: Record,
}

impl Issuer {
    pub fn terminal_receipt(&self, now: u64) -> Result<Option<TerminalReceipt>> {
        Ok(self.current(now)?.closed.clone())
    }

    /// Trusted sources only. Use the locked Planck adapter for both legs.
    pub fn reconcile_terminal(
        &mut self,
        a: &Approval,
        ends: [LegEnd; 2],
        ns: u64,
    ) -> Result<TerminalReceipt> {
        let s = self.current(ns / hedge::SEC)?;
        if s.latest(ns / hedge::SEC).is_none_or(|d| d.approval != *a) || ns < s.watch.last_ns {
            return Err(Error::Binding);
        }
        if let Some(old) = &s.closed {
            return if old.ends == ends {
                Ok(old.clone())
            } else {
                Err(Error::Diverged)
            };
        }
        let mut s = self.state.take().ok_or(Error::Poisoned)?;
        let (cmd, receipt) = match s.close(ends, ns) {
            Ok(pair) => pair,
            Err(e) => {
                self.state = Some(s);
                return Err(e);
            }
        };
        self.files.append_encoded(&cmd, &receipt)?;
        let result = s.closed.clone().ok_or(Error::Diverged)?;
        self.state = Some(s);
        Ok(result)
    }
}

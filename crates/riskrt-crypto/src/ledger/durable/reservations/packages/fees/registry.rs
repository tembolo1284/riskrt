//! Local paper fee identities and read-only cash reconciliation.
pub mod cash;
use super::super::super::{
    Error as Disk,
    stream::{self, Stream},
};
use super::{
    Config, Error, Evidence, LedgerEnvironment, LedgerScope, OrderCut, Result, difference, put,
    text,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

type Key = (u128, u64);
#[derive(Clone, Debug)]
/// One paper scope, a unique registry history and pinned fee then cash sources.
pub struct Policy {
    pub history: u128,
    pub scope: LedgerScope,
    pub sources: [u64; 2],
    pub max_rows: usize,
}
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub struct Totals {
    pub packages: usize,
    pub rows: usize,
    pub debit: u128,
    pub credit: u128,
    pub net: i128,
}

/// Opaque snapshot from a successful read-only replay of independent evidence.
#[derive(Clone, Debug)]
pub struct Claim {
    scope: LedgerScope,
    sources: [u64; 2],
    key: Key,
    hedge: Option<Key>,
    pin: Vec<u8>,
    lines: Vec<cash::Line>,
    last_ns: u64,
    debit: u128,
    credit: u128,
}
impl Claim {
    pub fn linear(c: &Config, path: &Path, now: u64, x: Evidence<'_>, pin: &[u8]) -> Result<Self> {
        let r = c.replay_linear_fees(path, now, x.clone(), pin)?;
        let cut = &x.fees.cut;
        Ok(Self {
            scope: cut.scope.clone(),
            sources: x.sources,
            key: cut.approval_id,
            hedge: None,
            lines: cash::lines(cut.approval_id, &r).collect(),
            last_ns: cut.end.at_ns,
            pin: r.pin,
            debit: r.debit,
            credit: r.credit,
        })
    }
    pub fn hedged(
        c: &Config,
        path: &Path,
        now: u64,
        a: Evidence<'_, OrderCut>,
        b: Evidence<'_, OrderCut>,
        pin: &[u8],
    ) -> Result<Self> {
        let r = c.replay_hedged_fees(path, now, a.clone(), b.clone(), pin)?;
        let cut = &a.fees.cut;
        Ok(Self {
            scope: cut.scope.clone(),
            sources: a.sources,
            key: cut.approval_id,
            hedge: Some(b.fees.cut.approval_id),
            lines: cash::lines(cut.approval_id, &r.original)
                .chain(cash::lines(b.fees.cut.approval_id, &r.hedge))
                .collect(),
            last_ns: cut.end.at_ns.max(b.fees.cut.end.at_ns),
            pin: r.checkpoint().to_vec(),
            debit: r.debit,
            credit: r.credit,
        })
    }
}

/// One exclusive local writer. Keep claims and their order outside both roots.
pub struct Registry {
    policy: Policy,
    logs: [Stream; 2],
    failed: bool,
    totals: Totals,
    pins: BTreeMap<Key, Vec<u8>>,
    approvals: BTreeSet<Key>,
    fees: BTreeSet<u128>,
    cash: BTreeSet<u128>,
}
impl Registry {
    pub fn create(primary: &Path, copy: &Path, policy: Policy) -> Result<Self> {
        Self::open(primary, copy, policy, None, true)
    }
    /// Require the complete independent archive in original acceptance order.
    pub fn recover(primary: &Path, copy: &Path, policy: Policy, archive: &[Claim]) -> Result<Self> {
        Self::open(primary, copy, policy, Some(archive), true)
    }
    fn open(
        primary: &Path,
        copy: &Path,
        policy: Policy,
        archive: Option<&[Claim]>,
        write: bool,
    ) -> Result<Self> {
        let s = &policy.scope;
        let [f, m] = policy.sources;
        if !s.is_valid()
            || s.environment != LedgerEnvironment::Paper
            || policy.history == 0
            || f == 0
            || m == 0
            || f == m
            || !(1..=65536).contains(&policy.max_rows)
        {
            return Err(Error::Binding);
        }
        let mut h = b"paper USD18".to_vec();
        put!(h, policy.history, f, m, policy.max_rows as u64);
        for x in [&s.venue, &s.account_id, &s.portfolio_id] {
            text(&mut h, x)
        }
        let new = archive.is_none();
        let a = stream::target(primary, new)?;
        let b = stream::target(copy, new)?;
        if a.starts_with(&b) || b.starts_with(&a) {
            return Err(Error::Binding);
        }
        if new {
            stream::initialize(&a)?;
            stream::initialize(&b)?
        }
        let logs = [
            Stream::open(a.join("fees.bin"), b"R11FP001", &h, new, write)?,
            Stream::open(b.join("fees.bin"), b"R11FR001", &h, new, write)?,
        ];
        let mut book = Self {
            policy,
            logs,
            failed: false,
            totals: Totals::default(),
            pins: BTreeMap::new(),
            approvals: BTreeSet::new(),
            fees: BTreeSet::new(),
            cash: BTreeSet::new(),
        };
        if let Some(claims) = archive {
            for x in claims {
                if !book.process(x, true)? {
                    return Err(Error::Checkpoint);
                }
            }
            for log in &mut book.logs {
                if log.read(b'P')?.is_some() {
                    return Err(Error::Checkpoint);
                }
            }
        }
        book.check(true)?;
        Ok(book)
    }

    fn check(&self, sync: bool) -> Result<()> {
        if self.failed {
            return Err(Disk::Poisoned.into());
        }
        for log in &self.logs {
            log.check(sync)?
        }
        Ok(())
    }
    pub fn totals(&self) -> Result<Totals> {
        self.check(false)?;
        Ok(self.totals)
    }
    /// True for a new whole package. Exact retries return false without appending.
    pub fn register(&mut self, x: &Claim) -> Result<bool> {
        self.check(false)?;
        self.process(x, false)
    }
    fn process(&mut self, x: &Claim, replay: bool) -> Result<bool> {
        if x.scope != self.policy.scope || x.sources != self.policy.sources {
            return Err(Error::Binding);
        }
        if let Some(old) = self.pins.get(&x.key) {
            return if *old == x.pin {
                Ok(false)
            } else {
                Err(Error::Conflict)
            };
        }
        if self.approvals.contains(&x.key)
            || x.hedge.is_some_and(|k| self.approvals.contains(&k))
            || x.lines
                .iter()
                .any(|l| self.fees.contains(&l.cash.fee_id) || self.cash.contains(&l.cash.id))
        {
            return Err(Error::Identity);
        }
        let mut t = self.totals;
        if t.packages >= 4096 || x.lines.len() > self.policy.max_rows - t.rows {
            return Err(Error::Capacity);
        }
        t.packages += 1;
        t.rows += x.lines.len();
        t.debit = t.debit.checked_add(x.debit).ok_or(Error::Overflow)?;
        t.credit = t.credit.checked_add(x.credit).ok_or(Error::Overflow)?;
        t.net = difference(t.credit, t.debit).map_err(|_| Error::Overflow)?;
        let mut end = Vec::new();
        put!(
            end,
            x.key.0,
            x.key.1,
            x.pin.len() as u64,
            t.packages as u64,
            t.rows as u64,
            t.debit,
            t.credit,
            t.net
        );

        // Any uncertain write invalidates this handle. Never repair on recovery.
        self.failed = true;
        for log in &mut self.logs {
            for (tag, bytes) in x
                .pin
                .chunks(4000)
                .map(|b| (b'P', b))
                .chain([(b'T', end.as_slice())])
            {
                if replay {
                    if log.read(tag)?.as_deref() != Some(bytes) {
                        return Err(Error::Checkpoint);
                    }
                } else {
                    log.append(tag, bytes)?
                }
            }
        }
        if !replay {
            for log in &self.logs {
                log.check(false)?
            }
        }
        self.pins.insert(x.key, x.pin.clone());
        self.approvals.insert(x.key);
        self.approvals.extend(x.hedge);
        for l in &x.lines {
            self.fees.insert(l.cash.fee_id);
            self.cash.insert(l.cash.id);
        }
        self.totals = t;
        self.failed = false;
        Ok(true)
    }
}

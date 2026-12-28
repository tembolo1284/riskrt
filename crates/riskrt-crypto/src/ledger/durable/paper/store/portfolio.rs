//! Reconcile one paper book against a complete, independently collected cut.
//! All clocks here are Unix seconds. Review never issues a permit.
mod project;
use super::PaperCoordinator;
use crate::{
    Asset, LedgerEnvironment, LedgerOrder, LedgerScope, OrderProgress, Reject, Units,
    collateral::{
        View,
        durable::{Error as PairError, packages as pair},
    },
    ledger::durable::paper::{MarketMark, PaperStatus},
    validation::{evidence_expiry, validate_policy_structure},
};
pub use project::{Change, Line, Report};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    pub scope: LedgerScope,
    pub policy: u64,
    pub ledger: u64,
    pub journal: u64,
    pub market: u64,
    pub account_source: u64,
    pub mark_source: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub asset: Asset,
    pub symbol: String,
    pub units: Units,
    pub settled: u128,
    pub held: u128,
    pub mark: MarketMark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Reserved,
    Working,
    Uncertain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commitment {
    pub order: LedgerOrder,
    pub progress: OrderProgress,
    pub state: State,
}

/// Package resources stay isolated. Signed base quantities have scale 18.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub scope: LedgerScope,
    pub policy: u64,
    pub balances: View,
    pub exposure: pair::PairExposure,
    pub hedge: pair::LegExposure,
    pub net: i128,
    pub pending: bool,
    pub hedge_unresolved: bool,
}

impl Paired {
    pub fn read(book: &pair::Issuer, now: u64) -> Result<Self, PairError> {
        let snap = book.snapshot(now)?;
        let d = snap.latest.ok_or(PairError::Binding)?;
        let exposure = book.exposure(&d.approval, now)?;
        let h = book.hedge_history(now)?;
        let net = exposure
            .unmatched_base_atoms
            .checked_add(h.leg.signed_base_atoms)
            .ok_or(PairError::Diverged)?;
        Ok(Self {
            scope: d.approval.request().package.scope.clone(),
            policy: d.approval.request().policy_version,
            balances: snap.balances,
            exposure,
            hedge: h.leg,
            net,
            pending: book.progress(now)?.pending().is_some()
                && book.terminal_receipt(now)?.is_none(),
            hedge_unresolved: book.hedge_record(now)?.is_some_and(|r| r.used.is_some())
                && h.receipt.is_none(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outside {
    Derivative,
    Collateral,
    Paired(Box<Paired>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub cut: Cut,
    pub observed: u64,
    pub complete: bool,
    pub cash: u128,
    pub held: u128,
    pub rows: Vec<Row>,
    pub open: Vec<Commitment>,
    pub outside: Option<Outside>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buy {
    pub id: String,
    pub asset: Asset,
    pub units: Units,
    pub lots: u64,
    pub limit_ticks: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Ledger,
    Binding,
    Resources,
    Commitments,
    Rows,
    Duplicate,
    Unsupported(Outside),
    Invalid(Reject),
    Mark(Asset, Reject),
}
impl From<Reject> for Block {
    fn from(r: Reject) -> Self {
        Self::Invalid(r)
    }
}

impl PaperCoordinator {
    /// The caller pins scope, versions and distinct trusted source IDs independently.
    pub fn portfolio_impact(
        &self,
        pin: &Cut,
        e: &Evidence,
        b: &Buy,
        now: u64,
    ) -> Result<Report, Block> {
        let status = self.status().map_err(|_| Block::Ledger)?;
        let v = &status.ledger;
        let policy = &self.state.policy;
        validate_policy_structure(policy)?;
        if pin != &e.cut
            || pin.scope != v.scope
            || pin.scope.environment != LedgerEnvironment::Paper
            || pin.policy != status.policy_version
            || pin.ledger != v.version
            || pin.journal != status.last_sequence
            || pin.market <= status.last_market_sequence
            || pin.account_source == 0
            || pin.mark_source == 0
            || pin.mark_source == pin.account_source
            || !e.complete
            || e.observed == 0
            || e.observed < status.last_event_at
        {
            return Err(Block::Binding);
        }
        if let Some(x) = &e.outside {
            return Err(Block::Unsupported(x.clone()));
        }
        let mut expiry = evidence_expiry(e.observed, now, policy.max_age_seconds)?;
        if (e.cash, e.held) != (v.cash_usd_atoms, v.held_usd_atoms) {
            return Err(Block::Resources);
        }
        match (&v.active_order_id, e.open.as_slice()) {
            (None, []) => {}
            (Some(id), [c]) => {
                let local = self.state.ledger.orders.get(id).ok_or(Block::Ledger)?;
                let a = self
                    .state
                    .approvals
                    .get(&local.order.approval_id)
                    .ok_or(Block::Ledger)?;
                if c.order != local.order
                    || c.progress != local.progress
                    || a.is_reserved() != (c.state == State::Reserved)
                    || (c.state == State::Working && c.progress.hold.remaining_lots == 0)
                {
                    return Err(Block::Commitments);
                }
            }
            _ => return Err(Block::Commitments),
        }
        if e.rows.len() != policy.products.len() {
            return Err(Block::Rows);
        }
        let mut marks = BTreeMap::new();
        for row in &e.rows {
            let a = row.asset;
            let bal = v.asset(a).ok_or(Block::Rows)?;
            let m = row.mark;
            if row.symbol != a.product() || marks.insert(a, m).is_some() {
                return Err(Block::Rows);
            }
            if row.units != bal.units || m.units != bal.units {
                return Err(Reject::UnitsMismatch.into());
            }
            if (row.settled, row.held) != (bal.position_atoms, bal.held_atoms) {
                return Err(Block::Resources);
            }
            if m.ticks == 0 || m.observed_at == 0 {
                return Err(Block::Mark(a, Reject::InvalidSnapshot));
            }
            expiry = expiry.min(
                evidence_expiry(m.observed_at, now, policy.max_age_seconds)
                    .map_err(|r| Block::Mark(a, r))?,
            );
        }
        if !crate::approval::valid_identifier(&b.id) || b.lots == 0 || b.limit_ticks == 0 {
            return Err(Reject::InvalidOrder.into());
        }
        if self.state.ledger.orders.contains_key(&b.id)
            || self
                .state
                .approvals
                .values()
                .any(|a| a.admission.intent.proposal_id == b.id)
        {
            return Err(Block::Duplicate);
        }
        project::calculate(policy, status, e, b, marks, now, expiry)
    }
}

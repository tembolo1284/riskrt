//! Independent single-use paper decisions against one existing paired hold.
use super::{
    Approval, Config, Error, ExposureReview, Issuer, Result, Risk, Role, SpotMark, State,
    hedge_wire,
};
use crate::{LinearInstrumentId, approval::valid_identifier};

pub(super) const SEC: u64 = 1_000_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HedgeRequest {
    pub review_sequence: u64,
    pub role: Role,
    /// Native signed spot lots or contracts. Positive buys.
    pub signed_quantity: i64,
    pub limit_ticks: u64,
    pub expires_ns: u64,
    pub spot: SpotMark,
    pub linear_id: LinearInstrumentId,
    pub linear_ticks: u64,
    pub linear_at_ns: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HedgeApproval {
    pub parent: Approval,
    pub review: ExposureReview,
    pub request: HedgeRequest,
    pub sequence: u64,
    pub at_ns: u64,
    pub residual_atoms: i128,
    pub projected_gross_cents: u128,
    pub required_collateral_cents: u128,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HedgeUse {
    pub approval_id: (u128, u64),
    pub sequence: u64,
    pub at_ns: u64,
    pub attempt_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HedgeRecord {
    pub approval: HedgeApproval,
    pub used: Option<HedgeUse>,
}

impl Config {
    /// Pin a symmetric price tolerance for new monitored paper histories.
    pub fn with_hedge_slippage(mut self, bps: u32) -> Result<Self> {
        if self.checkpoint.limits.is_none()
            || self.checkpoint.hedge_bps.is_some()
            || bps > self.opening.collar_bps
        {
            return Err(Error::Binding);
        }
        self.checkpoint.hedge_bps = Some(bps);
        Ok(self)
    }
}

impl Issuer {
    /// Historical evidence, including expired and superseded decisions until replaced.
    pub fn hedge_record(&self, now: u64) -> Result<Option<HedgeRecord>> {
        Ok(self.current(now)?.hedge.clone())
    }
    /// Trusted complete evidence only. Use the locked adapter for Planck.
    pub fn approve_hedge(
        &mut self,
        a: &Approval,
        q: &HedgeRequest,
        ns: u64,
    ) -> Result<HedgeApproval> {
        if self.current(ns / SEC)?.active()? != a {
            return Err(Error::Binding);
        }
        Ok(self.commit_hedge(q, None, ns)?.approval)
    }
    /// Resupply the exact independently checked request and still-current marks.
    pub fn consume_hedge(
        &mut self,
        h: &HedgeApproval,
        q: &HedgeRequest,
        attempt: &str,
        ns: u64,
    ) -> Result<HedgeUse> {
        if self.current(ns / SEC)?.hedge.as_ref().map(|r| &r.approval) != Some(h) || &h.request != q
        {
            return Err(Error::Binding);
        }
        self.commit_hedge(q, Some(attempt), ns)?
            .used
            .ok_or(Error::Diverged)
    }
    fn commit_hedge(&mut self, q: &HedgeRequest, id: Option<&str>, ns: u64) -> Result<HedgeRecord> {
        let s = self.current(ns / SEC)?;
        let row = s.hedge_candidate(q, id, ns)?;
        let (c, r) = hedge_wire::encode(&row, &s.progress);
        let mut s = self.state.take().ok_or(Error::Poisoned)?;
        self.files.append_encoded(&c, &r)?;
        s.accept_hedge(row.clone());
        self.state = Some(s);
        Ok(row)
    }
}

impl State {
    fn hedge_candidate(&self, q: &HedgeRequest, id: Option<&str>, ns: u64) -> Result<HedgeRecord> {
        let p = &self.progress;
        let a = self.active()?;
        let w = &self.watch;
        let review = w.last.ok_or(Risk::Active)?;
        if w.dirty
            || review.escalated()
            || review.approval_id != a.id()
            || review.sequence != q.review_sequence
            || p.pending().is_some()
            || p.record(q.role).is_some()
        {
            return Err(Risk::Active.into());
        }
        if self.hedge.as_ref().is_some_and(|h| h.used.is_some()) {
            return Err(Risk::Duplicate.into());
        }
        if ns < w.last_ns || ns / SEC < p.at {
            return Err(Risk::Time.into());
        }
        let seq = p.sequence.checked_add(1).ok_or(Risk::Overflow)?;
        if let Some(attempt) = id {
            let mut row = self.hedge.clone().ok_or(Error::Binding)?;
            let h = &row.approval;
            if h.sequence != p.sequence || h.parent != *a || h.request != *q || h.review != review {
                return Err(Error::Binding);
            }
            if !valid_identifier(attempt)
                || self.prior_release(attempt)
                || p.records().any(|r| {
                    r.consumption.attempt_id == attempt
                        || r.acceptance
                            .as_ref()
                            .is_some_and(|v| v.reference == attempt)
                })
            {
                return Err(Risk::Identity.into());
            }
            self.review_hedge(q, review, ns)?;
            row.used = Some(HedgeUse {
                approval_id: (a.id().0, h.sequence),
                sequence: seq,
                at_ns: ns,
                attempt_id: attempt.into(),
            });
            Ok(row)
        } else {
            if review.sequence != p.sequence {
                return Err(Risk::Conflict.into());
            }
            let (residual_atoms, projected_gross_cents, required_collateral_cents) =
                self.review_hedge(q, review, ns)?;
            Ok(HedgeRecord {
                approval: HedgeApproval {
                    parent: a.clone(),
                    review,
                    request: q.clone(),
                    sequence: seq,
                    at_ns: ns,
                    residual_atoms,
                    projected_gross_cents,
                    required_collateral_cents,
                },
                used: None,
            })
        }
    }
    fn accept_hedge(&mut self, row: HedgeRecord) {
        let (seq, ns) = row
            .used
            .as_ref()
            .map_or((row.approval.sequence, row.approval.at_ns), |u| {
                (u.sequence, u.at_ns)
            });
        self.progress.sequence = seq;
        self.progress.at = ns / SEC;
        self.watch.last_ns = ns;
        self.hedge = Some(row);
    }
    pub(super) fn replay_hedge(&mut self, c: &[u8], r: &[u8]) -> Result<()> {
        let (q, id, ns) = hedge_wire::decode(self.active()?, c)?;
        let row = self.hedge_candidate(&q, id.as_deref(), ns)?;
        let (expected, receipt) = hedge_wire::encode(&row, &self.progress);
        if c != expected || r != receipt {
            return Err(Error::Diverged);
        }
        self.accept_hedge(row);
        Ok(())
    }
}

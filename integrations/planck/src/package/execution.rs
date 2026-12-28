use super::{
    Book, Error, Evidence, HedgeAck, HedgeApproval, HedgeHistory, HedgeReceipt, HedgeRequest,
    HedgeUse, PaperPlan, Result,
};

pub(super) fn nanos() -> Result<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::Clock)?
        .as_nanos()
        .try_into()
        .map_err(|_| Error::Clock)
}

pub(super) struct Locked {
    pub pair: [Evidence; 2],
    pub hedge: Option<Evidence>,
}

impl Book<'_> {
    pub(super) fn lock_hedge(&self, pair: [Evidence; 2], at: u64) -> Result<Locked> {
        let mut hedge = None;
        if self.desk.extra.is_some()
            && let Some(h) = self.issuer.hedge_record(at)?
            && h.used.is_some()
        {
            let e = Evidence::hedge(self.desk, &h)?;
            let x = self.issuer.hedge_history(at)?;
            if pair
                .iter()
                .any(|v| v.order_id.is_some() && v.order_id == e.order_id)
                || !e.fills.starts_with(&x.fills)
                || x.ack.as_ref().is_some_and(|a| {
                    e.order_id != Some(a.order_id) || e.reference.as_ref() != Some(&a.reference)
                })
                || x.receipt
                    .as_ref()
                    .is_some_and(|r| e.end != Some(r.end) || e.fills != x.fills)
            {
                return Err(Error::Evidence);
            }
            hedge = Some(e);
        }
        Ok(Locked { pair, hedge })
    }

    /// Spend exactly once before returning the unapproved paper plan.
    pub fn prepare_hedge(
        &mut self,
        h: &HedgeApproval,
        q: &HedgeRequest,
        lifetime_ms: u64,
    ) -> Result<PaperPlan> {
        if self.desk.extra.is_none() {
            return Err(Error::Route);
        }
        let (_locks, _) = self.hedge_inputs()?;
        let row = self.hedge_record()?.ok_or(Error::Unresolved)?;
        if row.used.is_some() || &row.approval != h || q != &h.request {
            return Err(Error::Unresolved);
        }
        let e = Evidence::hedge(self.desk, &row)?;
        let plan = PaperPlan::prepare(&e.orders, &e.reports, 1, lifetime_ms)?;
        let ns = nanos()?;
        if plan.expires_ms() > q.expires_ns / 1_000_000 || ns / 1_000_000 >= plan.expires_ms() {
            return Err(Error::Clock);
        }
        self.issuer.consume_hedge(h, q, plan.digest(), ns)?;
        let after = nanos().map_err(|_| Error::Unresolved)?;
        if after < ns || after / 1_000_000 >= plan.expires_ms() {
            return Err(Error::Unresolved);
        }
        Ok(plan)
    }

    fn spent(&self) -> Result<HedgeUse> {
        self.hedge_record()?
            .and_then(|h| h.used)
            .ok_or(Error::Unresolved)
    }

    pub fn record_hedge(&mut self) -> Result<HedgeAck> {
        let locks = self.check()?;
        let e = locks.hedge.as_ref().ok_or(Error::Unresolved)?;
        let ack = HedgeAck {
            order_id: e.order_id.ok_or(Error::Unresolved)?,
            reference: e.reference.clone().ok_or(Error::Unresolved)?,
        };
        self.issuer
            .record_hedge(&self.spent()?, ack.clone(), nanos()?)?;
        Ok(ack)
    }

    /// Requires exact terminal evidence for the original pair and the hedge.
    pub fn reconcile_hedge(&mut self) -> Result<HedgeReceipt> {
        let (locks, ns) = self.complete_inputs()?;
        let end = locks
            .hedge
            .as_ref()
            .and_then(|h| h.end)
            .ok_or(Error::Unresolved)?;
        Ok(self.issuer.reconcile_hedge(&self.spent()?, end, ns)?)
    }

    pub fn hedge_history(&self) -> Result<HedgeHistory> {
        let (locks, ns) = self.complete_inputs()?;
        if locks.hedge.is_none() {
            return Err(Error::Unresolved);
        }
        Ok(self.issuer.hedge_history(ns / 1_000_000_000)?.clone())
    }
}

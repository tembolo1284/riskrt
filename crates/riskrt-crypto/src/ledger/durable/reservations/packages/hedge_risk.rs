//! Reprice the existing paper book without posting fills or reserving twice.
use super::{Error, ExposureReview, HedgeRequest, Result, Risk, Role, State, hedge::SEC};
use crate::{
    USD_ATOMS_PER_CENT as CENT,
    basis::{
        carry::{CarryReviewSpec, review_carry_package},
        total_base, unmatched_cents,
    },
    ledger::exact_quote_atoms,
    math::{buffered, inside_collar},
};

fn reduce(before: i128, delta: i128) -> Result<i128> {
    if delta == 0
        || before.signum() == delta.signum()
        || delta.unsigned_abs() > before.unsigned_abs()
    {
        return Err(Risk::Limits.into());
    }
    before.checked_add(delta).ok_or(Risk::Overflow.into())
}

impl State {
    pub(super) fn review_hedge(
        &self,
        q: &HedgeRequest,
        x: ExposureReview,
        ns: u64,
    ) -> Result<(i128, u128, u128)> {
        let cfg = &self.config;
        let limits = cfg.checkpoint.limits.ok_or(Error::Binding)?;
        let bps = cfg.checkpoint.hedge_bps.ok_or(Error::Binding)?;
        let o = &cfg.opening;
        let a = self.active()?;
        let r = a.request();
        let c = &r.package.change;
        let buy = q.signed_quantity > 0;
        let target = a.instruction(q.role);
        let v = self.view();
        let h = v.active.as_ref().ok_or(Risk::Active)?;
        if &a.reservation().after != v
            || x.mark != Some(q.spot)
            || q.linear_id != c.instrument_id
            || q.signed_quantity.signum() != target.signed_quantity.signum()
            || q.signed_quantity.unsigned_abs() > target.signed_quantity.unsigned_abs()
        {
            return Err(Error::Binding);
        }
        let first = x.since_ns.ok_or(Risk::Active)?;
        let last = self.fills.latest_ns().ok_or(Risk::Active)?;
        if q.expires_ns <= ns
            || q.expires_ns
                > first
                    .checked_add(limits.max_duration_ns)
                    .ok_or(Risk::Overflow)?
            || (q.expires_ns - 1) / SEC >= a.expires_at()
            || [q.spot.at_ns, q.linear_at_ns]
                .iter()
                .any(|&t| t < last || t > ns || q.expires_ns - t > limits.max_mark_age_ns)
        {
            return Err(Risk::Time.into());
        }
        if let Some(prev) = &self.hedge {
            let old = &prev.approval.request;
            if q.linear_at_ns < old.linear_at_ns
                || (q.linear_at_ns == old.linear_at_ns && q.linear_ticks != old.linear_ticks)
            {
                return Err(Risk::Conflict.into());
            }
        }
        let mut snapshot = o.snapshot.clone();
        let spot = snapshot.spot.get_mut(&c.asset).ok_or(Risk::Scope)?;
        let linear = snapshot
            .linear
            .get_mut(&c.instrument_id)
            .ok_or(Risk::Scope)?;
        let linear_buy = c.contracts_delta > 0;
        let (mark, units) = match q.role {
            Role::Spot => (q.spot.ticks, spot.units),
            Role::Linear => (q.linear_ticks, linear.position.units),
        };
        if q.spot.at_ns / SEC < spot.mark_observed_at
            || q.linear_at_ns / SEC < linear.mark.observed_at
            || q.limit_ticks == 0
            || q.linear_ticks == 0
            || !inside_collar(q.limit_ticks, mark, bps)
            || (buy && q.limit_ticks > target.limit_ticks)
            || (!buy && q.limit_ticks < target.limit_ticks)
            || !inside_collar(r.package.spot_limit_ticks, q.spot.ticks, o.collar_bps)
            || !inside_collar(r.linear_limit_ticks, q.linear_ticks, o.collar_bps)
            || (linear_buy && r.linear_limit_ticks > q.linear_ticks)
            || (!linear_buy && r.linear_limit_ticks < q.linear_ticks)
        {
            return Err(Risk::Price.into());
        }
        spot.mark_ticks = q.spot.ticks;
        spot.mark_observed_at = q.spot.at_ns / SEC;
        linear.mark.mark_ticks = q.linear_ticks;
        linear.mark.observed_at = q.linear_at_ns / SEC;
        let e = self.fills.exposure(a, self.progress.sequence)?;
        let scale = |n: u64, u| total_base(n, u).map_err(|_| Risk::Overflow);
        let magnitude = scale(q.signed_quantity.unsigned_abs(), units)?;
        let delta = if buy { magnitude } else { -magnitude };
        let residual = reduce(e.unmatched_base_atoms, delta)?;

        // Include actual spot fills plus the entire remaining working quantity.
        let (lots, price) = if q.role == Role::Spot {
            (q.signed_quantity.unsigned_abs(), q.limit_ticks)
        } else {
            (e.spot.remaining, r.package.spot_limit_ticks)
        };
        let sell = c.spot_lots_delta < 0;
        let ticks = if sell { price.max(q.spot.ticks) } else { price };
        let rest = if lots == 0 {
            0
        } else {
            exact_quote_atoms(lots, ticks, spot.units).map_err(|_| Risk::Overflow)?
        };
        let quote = e.spot.quote_atoms.checked_add(rest).ok_or(Risk::Overflow)?;
        let cents = quote.div_ceil(CENT);
        let fee = buffered(cents, o.fee_bps).map_err(|_| Risk::Overflow)? - cents;
        if fee > h.fee_atoms / CENT
            || (!sell && quote > h.purchase_atoms)
            || (sell && e.spot.filled.checked_add(lots).ok_or(Risk::Overflow)? > h.sell_lots)
        {
            return Err(Risk::InsufficientCash.into());
        }
        let locked = v
            .baseline_collateral_atoms
            .checked_add(h.extra_collateral_atoms)
            .ok_or(Risk::Overflow)?
            / CENT;
        let mut plan = o.plan.clone();
        plan.start_at = ns / SEC;
        let mut peak = 0;
        let mut gross = 0;
        let source = if q.role == Role::Spot {
            c.contracts_delta
        } else {
            c.spot_lots_delta
        };
        let filled = if q.role == Role::Spot {
            e.linear.filled
        } else {
            e.spot.filled
        };
        let signed = i64::try_from(filled).map_err(|_| Risk::Overflow)? * source.signum();
        // Repeat with the entire source order filled, including its working tail.
        for size in [signed, source] {
            let mut change = c.clone();
            let idx = match q.role {
                Role::Spot => {
                    change.spot_lots_delta = q.signed_quantity;
                    change.contracts_delta = size;
                    2
                }
                Role::Linear => {
                    change.spot_lots_delta = size;
                    change.contracts_delta = q.signed_quantity;
                    1
                }
            };
            let spec = CarryReviewSpec {
                change: &change,
                scenarios: &o.scenarios,
                rates: &o.rates,
                basis_limits: &o.basis_limits,
                plan: &plan,
                limits: &o.limits,
            };
            let report = review_carry_package(&o.universe, &snapshot, &spec, ns / SEC)
                .map_err(Risk::Review)?;
            if !report.all_within_limits || (q.expires_ns - 1) / SEC >= report.valid_until {
                return Err(Risk::Limits.into());
            }
            let before = report.phases[idx].basis.summary.assets[&c.asset].net_base_atoms;
            let after = &report.phases[3].basis.summary;
            if reduce(before, delta)? != after.assets[&c.asset].net_base_atoms {
                return Err(Error::Diverged);
            }
            let base = report.phases[0].basis.summary.assets[&c.asset].net_base_atoms;
            let exposure = before.checked_sub(base).ok_or(Risk::Overflow)?;
            let value = unmatched_cents(exposure, q.spot.ticks, snapshot.spot[&c.asset].units)
                .ok_or(Risk::Overflow)?;
            if exposure.unsigned_abs() > limits.max_base_atoms || value > limits.max_usd_cents {
                return Err(Risk::Limits.into());
            }
            gross = gross.max(after.gross_cents);
            for row in report.phases.iter().flat_map(|p| &p.collateral) {
                peak = peak.max(
                    row.initial_required_cents
                        .max(row.maintenance_required_cents),
                );
            }
        }
        if peak > locked {
            return Err(Risk::InsufficientCollateral.into());
        }
        Ok((residual, gross, peak))
    }
}

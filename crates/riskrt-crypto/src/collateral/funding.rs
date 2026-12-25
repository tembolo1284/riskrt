use super::{Error as E, Hold, Opening, Package, View};
use crate::basis::carry::{CarryReviewSpec, baseline, review_carry_package};
use crate::math::{buffered, inside_collar, notional};
use crate::{LedgerEnvironment, USD_ATOMS_PER_CENT};

fn atoms(cents: u128) -> Result<u128, E> {
    cents.checked_mul(USD_ATOMS_PER_CENT).ok_or(E::Overflow)
}

impl Opening {
    pub(super) fn initial(&self) -> Result<View, E> {
        let u = &self.universe;
        let s = &self.snapshot;
        if !self.scope.is_valid()
            || self.scope.environment != LedgerEnvironment::Paper
            || self.scope.portfolio_id != u.portfolio_id
            || u.linear.keys().any(|id| id.venue != self.scope.venue)
        {
            return Err(E::Scope);
        }
        if self.fee_bps > 10_000 || self.collar_bps > 10_000 || u.linear.is_empty() {
            return Err(E::Configuration);
        }
        let pool = atoms(s.collateral_cents)?;
        let cash = self
            .total_usd_atoms
            .checked_sub(pool)
            .ok_or(E::InsufficientCash)?;
        let (floor, valid_until) = baseline::floor(
            u,
            s,
            &self.plan,
            &self.scenarios,
            &self.rates,
            self.limits.collateral_buffer_cents,
        )?;
        let locked = atoms(floor)?;
        Ok(View {
            sequence: 0,
            at: self.plan.start_at,
            valid_until,
            cash_free_atoms: cash,
            baseline_collateral_atoms: locked,
            collateral_free_atoms: pool.checked_sub(locked).ok_or(E::InsufficientCollateral)?,
            free_lots: s.spot.iter().map(|(&a, v)| (a, v.available_lots)).collect(),
            active: None,
        })
    }

    pub(super) fn reserve(&self, p: &Package, v: &mut View) -> Result<(), E> {
        if p.scope != self.scope || p.change.instrument_id.venue != self.scope.venue {
            return Err(E::Scope);
        }
        if p.snapshot_version != self.snapshot.version
            || p.universe_version != self.universe.version
        {
            return Err(E::Version);
        }
        if v.at >= v.valid_until {
            return Err(E::Time);
        }
        let spec = CarryReviewSpec {
            change: &p.change,
            scenarios: &self.scenarios,
            rates: &self.rates,
            basis_limits: &self.basis_limits,
            plan: &self.plan,
            limits: &self.limits,
        };
        let report =
            review_carry_package(&self.universe, &self.snapshot, &spec, self.plan.start_at)?;
        if v.at >= report.valid_until {
            return Err(E::Time);
        }
        let (phase, stress) = report
            .phases
            .iter()
            .flat_map(|p| p.collateral.iter().map(|s| (p.phase, s)))
            .max_by_key(|(_, s)| s.initial_required_cents.max(s.maintenance_required_cents))
            .ok_or(E::Configuration)?;
        let peak = atoms(
            stress
                .initial_required_cents
                .max(stress.maintenance_required_cents),
        )?;
        let extra = peak
            .checked_sub(v.baseline_collateral_atoms)
            .ok_or(E::Configuration)?;
        v.collateral_free_atoms = v
            .collateral_free_atoms
            .checked_sub(extra)
            .ok_or(E::InsufficientCollateral)?;
        if !report.all_within_limits {
            return Err(E::Limits);
        }

        let asset = p.change.asset;
        let spot = self.snapshot.spot.get(&asset).ok_or(E::Configuration)?;
        let ticks = p.spot_limit_ticks;
        if ticks == 0 || !inside_collar(ticks, spot.mark_ticks, self.collar_bps) {
            return Err(E::Price);
        }
        let lots = p.change.spot_lots_delta.unsigned_abs();
        let buy = p.change.spot_lots_delta > 0;
        let fee_ticks = if buy {
            ticks
        } else {
            ticks.max(spot.mark_ticks)
        };
        let quote = notional(lots, fee_ticks, spot.units).map_err(|_| E::Overflow)?;
        let purchase = if buy { atoms(quote)? } else { 0 };
        let total = buffered(quote, self.fee_bps).map_err(|_| E::Overflow)?;
        let fee = atoms(total.checked_sub(quote).ok_or(E::Overflow)?)?;
        let debit = purchase.checked_add(fee).ok_or(E::Overflow)?;
        v.cash_free_atoms = v
            .cash_free_atoms
            .checked_sub(debit)
            .ok_or(E::InsufficientCash)?;
        let sell_lots = if buy { 0 } else { lots };
        let free = v.free_lots.get_mut(&asset).ok_or(E::Configuration)?;
        *free = free.checked_sub(sell_lots).ok_or(E::Configuration)?;
        v.active = Some(Hold {
            package: p.clone(),
            purchase_atoms: purchase,
            fee_atoms: fee,
            sell_lots,
            extra_collateral_atoms: extra,
            phase,
            stress: stress.clone(),
            frozen: false,
        });
        Ok(())
    }
}

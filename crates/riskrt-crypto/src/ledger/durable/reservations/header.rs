//! Canonical frozen inputs. Book::open has already checked matching keys,
//! units, instrument identities, paper scope and complete, idle balances.
use super::codec::{asset, balances, put, text};
use crate::Units;
use crate::collateral::{Opening, View};

fn units(b: &mut Vec<u8>, u: Units) {
    put!(
        b,
        u.quantity_atoms,
        u.quantity_scale,
        u.price_atoms,
        u.price_scale
    );
}

pub(super) fn encode(o: &Opening, capacity: usize, initial: &View) -> Vec<u8> {
    let mut b = Vec::new();
    let u = &o.universe;
    let s = &o.snapshot;
    let p = &o.plan;
    let l = &o.limits;
    let a = &o.basis_limits;
    for name in [&o.scope.venue, &o.scope.account_id, &o.scope.portfolio_id] {
        text(&mut b, name);
    }
    put!(
        b,
        capacity as u64,
        o.total_usd_atoms,
        o.fee_bps,
        o.collar_bps,
        u.version,
        u.max_age_seconds,
        s.version,
        s.observed_at,
        s.collateral_cents,
        p.start_at,
        p.end_at,
        a.max_gross_cents,
        a.max_abs_net_delta_cents,
        a.max_stress_loss_cents,
        a.max_initial_margin_cents,
        l.max_financing_debit_cents,
        l.max_funding_reserve_cents,
        l.max_gross_carry_debit_cents,
        l.max_stressed_initial_required_cents,
        l.collateral_buffer_cents,
        u.spot.len() as u64
    );
    for (&id, &unit) in &u.spot {
        let pos = &s.spot[&id];
        let f = p.financing[&id];
        b.push(asset(id));
        units(&mut b, unit);
        put!(
            b,
            pos.position_lots,
            pos.available_lots,
            pos.mark_ticks,
            pos.mark_observed_at,
            f.observed_at,
            f.annual_ppm
        );
    }
    put!(b, u.linear.len() as u64);
    for (id, c) in &u.linear {
        let pos = &s.linear[id];
        let m = o.rates[id];
        text(&mut b, &id.product_id);
        b.push(asset(c.asset));
        units(&mut b, c.units);
        put!(
            b,
            c.kind.expires_at().unwrap_or(0),
            pos.position.contracts,
            pos.mark.mark_ticks,
            pos.mark.observed_at,
            m.initial_bps,
            m.maintenance_bps
        );
        if let Some(f) = p.funding.get(id) {
            b.push(1);
            put!(
                b,
                f.observed_at,
                f.first_at,
                f.interval_seconds,
                f.rates_ppm.len() as u64
            );
            for rate in &f.rates_ppm {
                put!(b, *rate);
            }
        } else {
            b.push(0);
        }
    }
    put!(b, o.scenarios.len() as u64);
    for shock in &o.scenarios {
        text(&mut b, &shock.name);
        for x in shock.spot_bps.values().chain(shock.linear_bps.values()) {
            put!(b, *x);
        }
    }
    balances(&mut b, initial);
    b
}

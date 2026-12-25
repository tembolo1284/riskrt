use super::*;
use pauli_planck::ReportCheckpoint;
use planck_wire::{OrderAccepted, VenueMessage};
use std::num::NonZeroU64;

fn append(l: &Lab, message: VenueMessage) {
    let ids = l.ids(Spot);
    let mut reports = ReportJournal::recover(&l.dir(Spot).join("reports.journal"), &ids).unwrap();
    let cp = reports.checkpoint().clone();
    let next = ReportCheckpoint::new(
        cp.scope().clone(),
        cp.client_id(),
        cp.epoch(),
        NonZeroU64::new(cp.next_report().get() + 1).unwrap(),
    )
    .unwrap();
    reports.append(&cp, &message, &next).unwrap()
}

#[test]
fn preflight_rejects_wrong_terms_on_either_leg() {
    let l = Lab::new();
    for i in 0..12 {
        let mut r = l.r.clone();
        let mut cfg = l.cfg.clone();
        match i {
            0 => r.linear.post_only = true,
            1 => r.spot.post_only = true,
            2 => r.linear_limit_ticks += 1,
            3 => r.package.spot_limit_ticks -= 1,
            4 => r.package.change.contracts_delta = 1,
            5 => r.package.change.spot_lots_delta += 1,
            6 => r.spot.client_order_id = r.linear.client_order_id.clone(),
            7 => r.linear.leg_id.push('x'),
            8 => r.proposal_digest[0] ^= 1,
            9 => r.history += 1,
            10 => cfg.opening.universe.version += 1,
            _ => {
                cfg.opening
                    .universe
                    .spot
                    .values_mut()
                    .next()
                    .unwrap()
                    .quantity_scale -= 1
            }
        }
        let d = Desk::new(cfg, l.route.clone(), r, &l.source.0).unwrap();
        assert!(
            matches!(d.create(l.primary()), Err(Error::Order)),
            "case {i}"
        );
        assert!(!l.primary().exists())
    }
}

#[test]
fn pin_and_login_are_independent_of_economic_identity() {
    let l = Lab::new();
    let d = l.desk();
    let p = l.primary();
    let mut b = d.create(p).unwrap();
    b.issue().unwrap();
    drop(b);
    for i in 0..6 {
        let mut route = l.route.clone();
        let mut c = l.cfg.clone();
        match i {
            0 => route.epoch = NonZeroU64::MIN,
            1 => route.spot.symbol = route.linear.symbol,
            2 => route.spot.client = route.linear.client,
            3 => c.opening.scope.account_id.push('x'),
            4 => c.opening.scope.venue.push('x'),
            _ => c.opening.scope.portfolio_id.push('x'),
        }
        if let Ok(other) = Desk::new(c, route, l.r.clone(), &l.source.0) {
            assert_eq!(i, 0);
            assert!(other.recover(p, 1).is_err());
            assert!(other.retained_sequence().is_err());
        }
    }
    assert!(d.recover(p, 1).is_ok());
}

#[test]
fn legacy_reference_cannot_unlock_the_adapter() {
    let l = Lab::new();
    let p = l.primary();
    let mut w = l.cfg.create(p).unwrap();
    let t = l.r.proposed_at;
    let a = w.issue(&l.r, t).unwrap().approval;
    let u = w.consume(&a, &a.instruction(Spot), "fake", t).unwrap();
    w.record_paper_acceptance(&u, "untrusted", t).unwrap();
    drop(w);
    assert!(l.desk().recover(p, 3).is_err());
}

#[test]
fn lost_result_and_write_only_remain_blocked_after_restart() {
    for send in [false, true] {
        let l = Lab::new();
        let d = l.desk();
        let p = l.primary();
        let mut b = d.create(p).unwrap();
        let a = b.issue().unwrap().approval;
        let plan = b.consume(&a, Spot, 5000).unwrap();
        if send {
            l.send(Spot, plan, None)
        }
        drop(b);
        let saved = l.risk.bytes();
        let mut b = d.recover(p, 2).unwrap();
        assert!(matches!(b.record(Spot), Err(Error::Unresolved)));
        for role in [Spot, Linear] {
            assert!(b.consume(&a, role, 5000).is_err())
        }
        assert!(b.release_unsent(&a, "unused").is_err());
        assert_eq!(l.risk.bytes(), saved);
        drop(b);
        d.freeze(p, 2, &a).unwrap();
        assert_eq!(
            d.inspect(p, 3).unwrap().latest.unwrap().status,
            Status::Frozen
        );
        assert!(d.recover(p, 3).unwrap().consume(&a, Linear, 5000).is_err());
    }
}

#[test]
fn valid_pauli_claim_for_another_plan_cannot_resolve_the_attempt() {
    let l = Lab::new();
    let d = l.desk();
    let mut b = d.create(l.primary()).unwrap();
    let a = b.issue().unwrap().approval;
    let original = b.consume(&a, Spot, 5000).unwrap();
    let other = {
        let dir = l.dir(Spot);
        let ids = l.ids(Spot);
        let reports = ReportJournal::recover(&dir.join("reports.journal"), &ids).unwrap();
        let orders = OrderRegistry::recover(&dir.join("orders.journal"), &ids, &reports).unwrap();
        PaperPlan::prepare(&orders, &reports, 1, 10000).unwrap()
    };
    assert_ne!(original.digest(), other.digest());
    l.send(Spot, other, Some(50));
    assert!(matches!(b.record(Spot), Err(Error::Evidence)));
    assert!(b.consume(&a, Linear, 5000).is_err());
    assert_eq!(b.progress().unwrap().sequence, 2);
}

#[test]
fn acceptance_without_claim_or_with_impossible_time_is_refused() {
    for time in [None, Some(1), Some(u64::MAX)] {
        let l = Lab::new();
        let d = l.desk();
        let mut b = d.create(l.primary()).unwrap();
        let a = b.issue().unwrap().approval;
        let plan = b.consume(&a, Spot, 5000).unwrap();
        if time.is_some() {
            l.send(Spot, plan, None)
        }
        append(
            &l,
            VenueMessage::OrderAccepted(OrderAccepted {
                client_order_id: 1,
                order_id: 2,
                timestamp: time.unwrap_or(1),
            }),
        );
        assert!(b.record(Spot).is_err());
        assert!(b.consume(&a, Linear, 5000).is_err());
        assert_eq!(b.progress().unwrap().sequence, 2)
    }
}

#[test]
fn recheck_the_first_leg_before_spending_the_second() {
    let l = Lab::new();
    let d = l.desk();
    let p = l.primary();
    let mut b = d.create(p).unwrap();
    let a = b.issue().unwrap().approval;
    let reports = l.dir(Spot).join("reports.journal");
    let empty = fs::read(&reports).unwrap();
    l.send(Spot, b.consume(&a, Spot, 5000).unwrap(), Some(7));
    let ack = b.record(Spot).unwrap();
    let msg = ReportJournal::recover(&reports, &l.ids(Spot))
        .unwrap()
        .reports()[0]
        .message;
    append(&l, msg);
    let saved = l.risk.bytes();
    assert_eq!(b.record(Spot).unwrap(), ack);
    fs::write(reports, empty).unwrap();
    assert!(matches!(b.consume(&a, Linear, 5000), Err(Error::Evidence)));
    drop(b);
    assert!(d.recover(p, 3).is_err());
    assert_eq!(l.risk.bytes(), saved);
    assert_eq!(d.inspect(p, 3).unwrap().balances, a.reservation().after);
    d.freeze(p, 3, &a).unwrap();
}

#[test]
fn missing_outcome_corruption_alias_and_busy_writer_fail_closed() {
    let l = Lab::new();
    let d = l.desk();
    let mut b = d.create(l.primary()).unwrap();
    let a = b.issue().unwrap().approval;
    let busy = l.ids(Linear);
    assert!(b.consume(&a, Spot, 5000).is_err());
    drop(busy);
    l.send(Spot, b.consume(&a, Spot, 5000).unwrap(), Some(7));
    let f = l.dir(Spot).join("claims.journal");
    let bytes = fs::read(&f).unwrap();
    let saved = l.risk.bytes();
    let alias = l.dir(Spot).join("alias");
    fs::hard_link(&f, &alias).unwrap();
    assert!(b.record(Spot).is_err());
    fs::remove_file(alias).unwrap();
    let mut damaged = bytes.clone();
    damaged[2] ^= 1;
    fs::write(&f, damaged).unwrap();
    assert!(b.record(Spot).is_err());
    let end = bytes[..bytes.len() - 1]
        .iter()
        .rposition(|x| *x == b'\n')
        .unwrap();
    fs::write(&f, &bytes[..=end]).unwrap();
    assert!(matches!(b.record(Spot), Err(Error::Unresolved)));
    assert!(b.consume(&a, Linear, 5000).is_err());
    assert_eq!(l.risk.bytes(), saved);
}

#[test]
fn later_fills_and_cancels_require_phase_ten_reconciliation() {
    use planck_wire::{CancelReason, Canceled, Executed, Liquidity};
    for fill in [true, false] {
        let l = Lab::new();
        let d = l.desk();
        let mut b = d.create(l.primary()).unwrap();
        let a = b.issue().unwrap().approval;
        l.send(Spot, b.consume(&a, Spot, 5000).unwrap(), Some(7));
        b.record(Spot).unwrap();
        let saved = l.risk.bytes();
        let timestamp = (riskrt_planck::gate::unix_millis().unwrap() + 1) * 1_000_000;
        append(
            &l,
            if fill {
                VenueMessage::Executed(Executed {
                    liquidity: Liquidity::Maker,
                    order_id: 7,
                    match_id: 1,
                    price: 9_000_000,
                    qty: 400_000,
                    leaves: 600_000,
                    timestamp,
                })
            } else {
                VenueMessage::Canceled(Canceled {
                    reason: CancelReason::Disconnected,
                    order_id: 7,
                    qty: 1_000_000,
                    timestamp,
                })
            },
        );
        assert!(matches!(b.consume(&a, Linear, 5000), Err(Error::Evidence)));
        assert_eq!(l.risk.bytes(), saved);
        assert_eq!(b.snapshot().unwrap().balances, a.reservation().after);
    }
}

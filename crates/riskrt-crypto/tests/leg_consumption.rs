#![cfg(unix)]
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/packages.rs"]
mod seed;
use common::Lab;
use riskrt_crypto::Asset;
use riskrt_crypto::collateral::{
    Error as Risk,
    durable::{Error, packages::*},
};
use seed::fixture;

#[test]
fn either_order_restarts_after_each_transition() {
    for (first, second) in [(Role::Spot, Role::Linear), (Role::Linear, Role::Spot)] {
        let l = Lab::new();
        let p = &l.primary.0;
        let (c, r, t, proof) = fixture(l.cp.clone());
        let mut w = c.create(p).unwrap();
        let d = w.issue(&r, t).unwrap();
        let a = &d.approval;
        let one = a.instruction(first);
        let two = a.instruction(second);
        let used = w.consume(a, &one, "one", t + 1).unwrap();
        assert_eq!(used.sequence, 2);
        drop(w);
        let mut w = c.recover(p, 2).unwrap();
        let saved = l.bytes();
        assert_eq!(w.issue(&r, t + 2).unwrap(), d);
        assert_eq!(w.progress(t + 2).unwrap().pending(), Some(&used));
        for attempt in ["one", "replacement"] {
            assert!(matches!(
                w.consume(a, &one, attempt, t + 2),
                Err(Error::Book(Risk::Duplicate))
            ));
        }
        assert!(matches!(
            w.consume(a, &two, "two", t + 2),
            Err(Error::Book(Risk::Active))
        ));
        assert!(matches!(
            w.release_unsent(a, &proof, t + 2),
            Err(Error::Book(Risk::Active))
        ));
        assert_eq!(l.bytes(), saved);
        let ack = w
            .record_paper_acceptance(&used, "accepted-1", t + 2)
            .unwrap();
        assert_eq!(ack.consumption_id, (73, 2));
        drop(w);
        let mut w = c.recover(p, 3).unwrap();
        let saved = l.bytes();
        assert_eq!(
            w.record_paper_acceptance(&used, "accepted-1", t + 3)
                .unwrap(),
            ack
        );
        assert!(matches!(
            w.record_paper_acceptance(&used, "different", t + 3),
            Err(Error::Book(Risk::Conflict))
        ));
        assert!(matches!(
            w.consume(a, &two, "one", t + 3),
            Err(Error::Book(Risk::Duplicate))
        ));
        assert!(matches!(
            w.release_unsent(a, &proof, t + 3),
            Err(Error::Book(Risk::Active))
        ));
        assert_eq!(l.bytes(), saved);
        let other = w.consume(a, &two, "two", t + 3).unwrap();
        drop(w);
        let mut w = c.recover(p, 4).unwrap();
        assert_eq!(w.progress(t + 4).unwrap().pending(), Some(&other));
        assert!(matches!(
            w.record_paper_acceptance(&other, "accepted-1", t + 4),
            Err(Error::Book(Risk::Duplicate))
        ));
        w.record_paper_acceptance(&other, "accepted-2", t + 4)
            .unwrap();
        let complete = w.progress(t + 4).unwrap();
        assert!(complete.pending().is_none());
        assert_eq!(complete.sequence, 5);
        assert_eq!(complete.record(second).unwrap().consumption, other);
        drop(w);
        assert_eq!(c.retained_sequence().unwrap(), 5);
        assert_eq!(c.inspect_progress(p, 5, t + 5).unwrap(), complete);
        let mut w = c.recover(p, 5).unwrap();
        let saved = l.bytes();
        for intent in [&one, &two] {
            assert!(matches!(
                w.consume(a, intent, "again", t + 5),
                Err(Error::Book(Risk::Duplicate))
            ));
        }
        assert!(matches!(
            w.release_unsent(a, &proof, t + 6),
            Err(Error::Book(Risk::Active))
        ));
        assert_eq!(w.snapshot(t + 6).unwrap().balances, a.reservation().after);
        assert_eq!(l.bytes(), saved);
    }
}

#[test]
fn normalized_terms_and_attempt_are_checked_before_writing() {
    let l = Lab::new();
    let (c, r, t, _) = fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let s = a.instruction(Role::Spot);
    let h = a.instruction(Role::Linear);
    assert_eq!((s.signed_quantity, h.signed_quantity), (1_000_000, -1));
    let saved = l.bytes();
    for n in 0..13 {
        let mut bad = if n == 12 { h.clone() } else { s.clone() };
        match n {
            0 => bad.approval_id.0 += 1,
            1 => bad.approval_id.1 += 1,
            2 => bad.scope.account_id.push('x'),
            3 => bad.scope.portfolio_id.push('x'),
            4 => bad.proposal_digest[1] ^= 1,
            5 => bad.role = Role::Linear,
            6 => bad.product = Product::Spot(Asset::Eth),
            7 => bad.signed_quantity = -bad.signed_quantity,
            8 => bad.limit_ticks += 1,
            9 => bad.leg.leg_id.push('x'),
            10 => bad.leg.client_order_id.push('x'),
            11 => bad.leg.post_only = false,
            _ => bad.product = s.product.clone(),
        }
        assert!(matches!(
            w.consume(&a, &bad, "attempt", t),
            Err(Error::Book(Risk::Conflict))
        ));
    }
    for bad in ["", "a b", &"x".repeat(65)] {
        assert!(matches!(
            w.consume(&a, &s, bad, t),
            Err(Error::Book(Risk::Identity))
        ));
    }
    assert_eq!(saved, l.bytes());
    assert_eq!(w.consume(&a, &s, "attempt", t).unwrap().sequence, 2);
}

#[test]
fn receipt_identity_and_time_are_bound() {
    let l = Lab::new();
    let (c, r, t, _) = fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let u = w
        .consume(&a, &a.instruction(Role::Linear), "L", t + 2)
        .unwrap();
    let saved = l.bytes();
    for n in 0..5 {
        let mut bad = u.clone();
        match n {
            0 => bad.at += 1,
            1 => bad.sequence += 1,
            2 => bad.attempt_id.push('x'),
            3 => bad.instruction.role = Role::Spot,
            _ => bad.instruction.limit_ticks += 1,
        }
        assert!(matches!(
            w.record_paper_acceptance(&bad, "ok", t + 2),
            Err(Error::Book(Risk::Conflict))
        ));
    }
    assert!(matches!(
        w.record_paper_acceptance(&u, "", t + 2),
        Err(Error::Book(Risk::Identity))
    ));
    assert!(matches!(
        w.record_paper_acceptance(&u, "ok", t + 1),
        Err(Error::Book(Risk::Time))
    ));
    assert!(matches!(w.freeze(&a, t + 1), Err(Error::Book(Risk::Time))));
    assert!(matches!(w.snapshot(t + 1), Err(Error::Book(Risk::Time))));
    assert_eq!(saved, l.bytes());
}

#[test]
fn late_acceptance_never_extends_the_second_deadline() {
    for ttl in [2, 30] {
        let l = Lab::new();
        let (c, mut r, t, proof) = fixture(l.cp.clone());
        r.requested_expires_at = t + ttl;
        let mut w = c.create(&l.primary.0).unwrap();
        let a = w.issue(&r, t).unwrap().approval;
        let end = t + ttl.min(6);
        let used = w
            .consume(&a, &a.instruction(Role::Spot), "S", end - 1)
            .unwrap();
        w.record_paper_acceptance(&used, "late", end).unwrap();
        drop(w);
        let mut w = c.recover(&l.primary.0, 3).unwrap();
        let saved = l.bytes();
        assert_eq!(w.issue(&r, end).unwrap().status, Status::ExpiredHeld);
        for now in [end - 1, end, end + 1] {
            assert!(matches!(
                w.consume(&a, &a.instruction(Role::Linear), "L", now),
                Err(Error::Book(Risk::Time))
            ));
        }
        assert!(matches!(
            w.release_unsent(&a, &proof, end),
            Err(Error::Book(Risk::Active))
        ));
        assert_eq!(saved, l.bytes());
    }
}

#[test]
fn prior_unsent_package_cannot_spend_or_lend_its_evidence() {
    let l = Lab::new();
    let (c, mut r, t, proof) = fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let old = w.issue(&r, t).unwrap().approval;
    let close = w.release_unsent(&old, &proof, t).unwrap();
    let prior = old.instruction(Role::Spot);
    assert!(matches!(
        w.consume(&old, &prior, "A", t),
        Err(Error::Book(Risk::Conflict))
    ));
    r.package.id.push('2');
    r.proposal_id.push('2');
    r.proposal_digest = [2; 32];
    r.spot.client_order_id.push('2');
    r.linear.client_order_id.push('2');
    let a = w.issue(&r, t).unwrap().approval;
    assert!(matches!(
        w.consume(&old, &prior, "A", t),
        Err(Error::Book(Risk::Conflict))
    ));
    let used = w.consume(&a, &a.instruction(Role::Spot), "B", t).unwrap();
    assert_eq!(used.sequence, 4);
    assert_eq!(w.release_unsent(&old, &proof, t).unwrap(), close);
    assert!(matches!(
        w.record_paper_acceptance(&used, &proof, t),
        Err(Error::Book(Risk::Duplicate))
    ));
    assert_eq!(w.snapshot(t).unwrap().balances, a.reservation().after);
}

#[test]
fn identical_spot_cannot_import_evidence_from_a_different_pair() {
    let (l, m) = (Lab::new(), Lab::new());
    let (c, r, t, _) = fixture(l.cp.clone());
    let (d, mut changed, _, _) = fixture(m.cp.clone());
    changed.linear.post_only = false;
    let mut w = c.create(&l.primary.0).unwrap();
    let mut v = d.create(&m.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let b = v.issue(&changed, t).unwrap().approval;
    let spot = a.instruction(Role::Spot);
    let local = w.consume(&a, &spot, "S", t).unwrap();
    let foreign = v.consume(&b, &spot, "S", t).unwrap();
    assert_eq!(local.instruction, foreign.instruction);
    assert_ne!(local.approval(), foreign.approval());
    let saved = l.bytes();
    assert!(matches!(
        w.record_paper_acceptance(&foreign, "wrong", t),
        Err(Error::Book(Risk::Conflict))
    ));
    assert_eq!(saved, l.bytes());
}

#[test]
fn expiry_before_first_use_keeps_unsent_release_available() {
    let l = Lab::new();
    let (c, r, t, proof) = fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let end = a.expires_at();
    let saved = l.bytes();
    for role in [Role::Spot, Role::Linear] {
        assert!(matches!(
            w.consume(&a, &a.instruction(role), "late", end),
            Err(Error::Book(Risk::Time))
        ));
    }
    assert_eq!(saved, l.bytes());
    assert!(
        w.release_unsent(&a, &proof, end)
            .unwrap()
            .after
            .active
            .is_none()
    );
}

#![cfg(unix)]
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/packages.rs"]
mod support;
use common::Lab;
use riskrt_crypto::collateral::{
    Error as Risk,
    durable::{Checkpoint, Error, Store, packages::*},
};
use riskrt_crypto::ledger::durable::DurableLedgerError as Io;
use riskrt_crypto::{Asset::Btc, LedgerEnvironment, USD_ATOMS_PER_CENT as C};
use std::fs;
use support::fixture;

fn second(r: &Request) -> Request {
    let mut b = r.clone();
    for s in [
        &mut b.package.id,
        &mut b.proposal_id,
        &mut b.spot.client_order_id,
        &mut b.linear.client_order_id,
    ] {
        s.push('2')
    }
    b.proposal_digest = [2; 32];
    b
}

#[test]
fn issue_replay_expire_and_release_exactly_once() {
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, proof) = fixture(l.cp.clone());
    let mut w = c.create(p).unwrap();
    let start = w.snapshot(t).unwrap();
    let d = w.issue(&r, t).unwrap();
    let a = &d.approval;
    assert_eq!(a.id(), (73, 1));
    assert_eq!(a.request(), &r);
    assert_eq!(a.expires_at(), t + 6);
    let v = &a.reservation().after;
    let h = v.active.as_ref().unwrap();
    assert_eq!(
        (h.purchase_atoms, h.fee_atoms, h.extra_collateral_atoms),
        (90_000 * C, 900 * C, 19_413 * C)
    );
    assert_eq!(
        (v.cash_free_atoms, v.collateral_free_atoms),
        (9_100 * C, 87 * C)
    );
    let before = l.bytes();
    assert_eq!(w.issue(&r, t + 1).unwrap(), d);
    assert!(matches!(
        w.issue(&second(&r), t + 1),
        Err(Error::Book(Risk::Active))
    ));
    drop(w);
    assert_eq!(c.retained_sequence().unwrap(), 1);
    let mut w = c.recover(p, 1).unwrap();
    assert_eq!(w.issue(&r, t + 5).unwrap(), d);
    let expired = w.issue(&r, t + 6).unwrap();
    assert_eq!(expired.approval, *a);
    assert_eq!(expired.status, Status::ExpiredHeld);
    assert_eq!(&w.snapshot(t + 6).unwrap().balances, v);
    assert_eq!(before, l.bytes());
    assert!(matches!(
        w.release_unsent(a, "", t + 6),
        Err(Error::Book(Risk::Identity))
    ));
    let close = w.release_unsent(a, &proof, t + 6).unwrap();
    let mut expected = start.balances;
    expected.sequence = 2;
    expected.at = t + 6;
    assert_eq!(close.after, expected);
    drop(w);
    let saved = l.bytes();
    let mut w = c.recover(p, 2).unwrap();
    assert_eq!(w.release_unsent(a, &proof, t + 9).unwrap(), close);
    assert!(matches!(
        w.freeze(a, t + 9),
        Err(Error::Book(Risk::Conflict))
    ));
    assert_eq!(w.issue(&r, t + 9).unwrap().status, Status::Released);
    assert!(matches!(w.snapshot(t), Err(Error::Book(Risk::Time))));
    assert_eq!(saved, l.bytes());
}

#[test]
fn settled_sale_reserves_no_proceeds_and_caps_deadline() {
    let l = Lab::new();
    let (mut c, mut r, t, proof) = fixture(l.cp.clone());
    let s = c.opening.snapshot.spot.get_mut(&Btc).unwrap();
    s.position_lots = 1_000_000;
    s.available_lots = 1_000_000;
    c.opening.basis_limits.max_abs_net_delta_cents = 180_000;
    r.package.change.spot_lots_delta = -1_000_000;
    r.package.change.contracts_delta = 1;
    r.requested_expires_at = t + 2;
    let mut w = c.create(&l.primary.0).unwrap();
    r.linear_limit_ticks += 1;
    assert!(matches!(w.issue(&r, t), Err(Error::Book(Risk::Price))));
    r.linear_limit_ticks -= 1;
    let a = w.issue(&r, t).unwrap().approval;
    assert_eq!(a.expires_at(), t + 2);
    let v = &a.reservation().after;
    assert_eq!((v.free_lots[&Btc], v.cash_free_atoms), (0, 99_100 * C));
    assert_eq!(v.active.as_ref().unwrap().sell_lots, 1_000_000);
    assert_eq!(
        w.release_unsent(&a, &proof, t + 1).unwrap().after.free_lots[&Btc],
        1_000_000
    );
}

#[test]
fn invalid_inputs_never_advance_a_stream() {
    let l = Lab::new();
    let (c, r, t, _) = fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let before = l.bytes();
    macro_rules! reject{
 ($e:pat,$($field:ident).+,$value:expr)=>{{
 let mut b=r.clone(); b.$($field).+ = $value;
 assert!(matches!(w.issue(&b,t),Err($e)),stringify!($($field).+));
 }};
 }
    reject!(Error::Binding, history, 74);
    reject!(Error::Book(Risk::Version), version, 2);
    reject!(Error::Book(Risk::Version), policy_version, 8);
    reject!(Error::Book(Risk::Version), package.snapshot_version, 0);
    reject!(Error::Book(Risk::Version), package.universe_version, 0);
    reject!(
        Error::Book(Risk::Scope),
        package.scope.account_id,
        "other".into()
    );
    reject!(
        Error::Book(Risk::Scope),
        package.scope.environment,
        LedgerEnvironment::Live
    );
    reject!(
        Error::Book(Risk::Scope),
        package.change.instrument_id.venue,
        "other".into()
    );
    reject!(Error::Book(Risk::Identity), proposal_digest, [0; 32]);
    reject!(Error::Book(Risk::Identity), proposal_id, "bad name".into());
    reject!(Error::Book(Risk::Identity), package.id, "?".into());
    reject!(
        Error::Book(Risk::Identity),
        spot.leg_id,
        r.linear.leg_id.clone()
    );
    reject!(
        Error::Book(Risk::Identity),
        linear.client_order_id,
        r.spot.client_order_id.clone()
    );
    reject!(Error::Book(Risk::Identity), linear.leg_id, "x".repeat(65));
    reject!(Error::Book(Risk::Time), proposed_at, t + 1);
    reject!(Error::Book(Risk::Time), requested_expires_at, t);
    reject!(Error::Book(Risk::Time), requested_expires_at, t + 301);
    reject!(Error::Book(Risk::Time), requested_expires_at, u64::MAX);
    reject!(Error::Book(Risk::Price), linear_limit_ticks, 0);
    reject!(Error::Book(Risk::Price), linear_limit_ticks, 9_099_999);
    reject!(Error::Book(Risk::Price), linear_limit_ticks, 9_191_001);
    reject!(
        Error::Book(Risk::Price),
        package.spot_limit_ticks,
        9_090_001
    );
    reject!(
        Error::Book(Risk::Review(_)),
        package.change.contracts_delta,
        0
    );
    assert!(matches!(w.issue(&r, t + 6), Err(Error::Book(Risk::Time))));
    assert_eq!(l.bytes(), before);
    assert!(w.snapshot(t).unwrap().latest.is_none());
    w.issue(&r, t).unwrap();
    reject!(Error::Book(Risk::Conflict), spot.post_only, false);
    reject!(Error::Book(Risk::Conflict), linear.leg_id, "hedge".into());
    reject!(Error::Book(Risk::Conflict), proposal_digest, [2; 32]);
    reject!(
        Error::Book(Risk::Conflict),
        package.change.spot_lots_delta,
        1
    );
    reject!(Error::Book(Risk::Conflict), requested_expires_at, t + 2);
    reject!(Error::Book(Risk::Conflict), linear_limit_ticks, 9_100_001);
    assert_eq!(w.snapshot(t).unwrap().balances.sequence, 1);
}

#[test]
fn independent_endpoint_budget_is_mandatory() {
    for (n, expected) in [
        Risk::InsufficientCash,
        Risk::InsufficientCollateral,
        Risk::Limits,
    ]
    .into_iter()
    .enumerate()
    {
        let l = Lab::new();
        let (mut c, r, t, _) = fixture(l.cp.clone());
        match n {
            0 => c.opening.total_usd_atoms = 110_900 * C - 1,
            1 => c.opening.snapshot.collateral_cents = 19_912,
            _ => c.opening.limits.max_funding_reserve_cents = 302,
        }
        let mut w = c.create(&l.primary.0).unwrap();
        let before = l.bytes();
        assert!(matches!(w.issue(&r,t),Err(Error::Book(e)) if e==expected));
        assert_eq!(before, l.bytes());
        assert_eq!(w.snapshot(t).unwrap().balances.sequence, 0);
    }
}

#[test]
fn no_reuse_across_orders_proposals_or_proofs() {
    let l = Lab::new();
    let (c, r, t, proof) = fixture(l.cp.clone());
    let p = &l.primary.0;
    let mut w = c.create(p).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let done = w.release_unsent(&a, &proof, t).unwrap();
    drop(w);
    let mut w = c.recover(p, 2).unwrap();
    let b = second(&r);
    for n in 0..4 {
        let mut bad = b.clone();
        match n {
            0 => bad.proposal_id = r.proposal_id.clone(),
            1 => bad.proposal_digest = r.proposal_digest,
            2 => bad.spot.client_order_id = r.linear.client_order_id.clone(),
            _ => bad.linear.client_order_id = r.spot.client_order_id.clone(),
        }
        assert!(matches!(
            w.issue(&bad, t),
            Err(Error::Book(Risk::Duplicate))
        ));
    }
    let next = w.issue(&b, t).unwrap().approval;
    assert_eq!(next.id(), (73, 3));
    assert_eq!(w.issue(&r, t).unwrap().status, Status::Released);
    assert_eq!(w.release_unsent(&a, &proof, t).unwrap(), done);
    assert!(matches!(
        w.release_unsent(&next, &proof, t),
        Err(Error::Book(Risk::Duplicate))
    ));
    assert_eq!(w.snapshot(t).unwrap().balances, next.reservation().after);
    w.release_unsent(&next, "second-proof", t).unwrap();
    let mut third = second(&b);
    third.proposal_digest = [3; 32];
    assert!(matches!(
        w.issue(&third, t),
        Err(Error::Book(Risk::Capacity))
    ));
}

#[test]
fn freeze_keeps_every_hold_and_rejects_foreign_approval() {
    let l = Lab::new();
    let (c, r, t, proof) = fixture(l.cp.clone());
    let p = &l.primary.0;
    let mut w = c.create(p).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let other = Lab::new();
    let (mut cfg, mut req, _, _) = fixture(Checkpoint::new(&other.archive.0, 74).unwrap());
    cfg.policy_version = 8;
    req.policy_version = 8;
    req.history = 74;
    let foreign = cfg
        .create(&other.primary.0)
        .unwrap()
        .issue(&req, t)
        .unwrap()
        .approval;
    assert!(matches!(
        w.release_unsent(&foreign, &proof, t),
        Err(Error::Book(Risk::Conflict))
    ));
    let frozen = w.freeze(&a, t + 10).unwrap();
    drop(w);
    let saved = l.bytes();
    let mut w = c.recover(p, 2).unwrap();
    assert_eq!(w.freeze(&a, t + 11).unwrap(), frozen);
    assert!(frozen.after.active.unwrap().frozen);
    assert_eq!(w.issue(&r, t + 11).unwrap().status, Status::Frozen);
    assert!(matches!(
        w.release_unsent(&a, &proof, t + 11),
        Err(Error::Book(Risk::Frozen))
    ));
    assert_eq!(l.bytes(), saved);
}

#[test]
fn bind_all_headers_and_disallow_legacy_open() {
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, _) = fixture(l.cp.clone());
    c.create(p).unwrap().issue(&r, t).unwrap();
    let saved = l.bytes();
    assert!(matches!(c.inspect(p, 2, t), Err(Error::Rollback)));
    assert!(matches!(
        Store::recover(p, c.opening.clone(), 2, 1),
        Err(Error::Disk(Io::BadMagic))
    ));
    assert!(matches!(
        l.cp.recover(p, c.opening.clone(), 2, 1),
        Err(Error::Disk(Io::BadMagic))
    ));
    for i in 0..6 {
        let mut b = c.clone();
        match i {
            0 => b.policy_version += 1,
            1 => b.opening.fee_bps += 1,
            2 => b.opening.scope.account_id.push('2'),
            3 => b.capacity += 1,
            4 => b.checkpoint = Checkpoint::new(&l.archive.0, 44).unwrap(),
            _ => b.opening.limits.max_funding_reserve_cents += 1,
        }
        assert!(matches!(b.recover(p, 1), Err(Error::Binding)));
        assert!(matches!(b.retained_sequence(), Err(Error::Binding)));
    }
    assert_eq!(saved, l.bytes());
}

#[test]
fn retained_history_rejects_stale_pair_and_mixed_receipts() {
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, proof) = fixture(l.cp.clone());
    let mut w = c.create(p).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let old = l.bytes();
    w.release_unsent(&a, &proof, t).unwrap();
    drop(w);
    let current = l.bytes();
    fs::write(p.join("receipts.bin"), &old[1]).unwrap();
    assert!(matches!(c.inspect(p, 1, t), Err(Error::Diverged)));
    fs::write(p.join("commands.bin"), &old[0]).unwrap();
    assert!(matches!(c.recover(p, 1), Err(Error::Rollback)));
    assert_eq!(c.retained_sequence().unwrap(), 2);
    for (name, bytes) in ["commands.bin", "receipts.bin"].iter().zip(&current) {
        fs::write(p.join(name), bytes).unwrap()
    }
    assert_eq!(
        c.inspect(p, 2, t).unwrap().latest.unwrap().status,
        Status::Released
    );
    let mut k = current[2].clone();
    *k.last_mut().unwrap() ^= 1;
    fs::write(l.archive.0.join("checkpoints.bin"), k).unwrap();
    assert!(matches!(
        c.retained_sequence(),
        Err(Error::Disk(Io::BadChecksum))
    ));
    assert!(c.recover(p, 0).is_err());
}

#[test]
fn complete_frames_from_another_proposal_cannot_close_a_hold() {
    let (a, b) = (Lab::new(), Lab::new());
    let (ca, r, t, proof) = fixture(a.cp.clone());
    let (cb, mut other, _, _) = fixture(b.cp.clone());
    other.proposal_digest = [9; 32];
    ca.create(&a.primary.0).unwrap().issue(&r, t).unwrap();
    let mut w = cb.create(&b.primary.0).unwrap();
    let approval = w.issue(&other, t).unwrap().approval;
    let prefix = b.bytes();
    w.release_unsent(&approval, &proof, t).unwrap();
    drop(w);
    let mut mix = a.bytes();
    let paths = [
        a.primary.0.join("commands.bin"),
        a.primary.0.join("receipts.bin"),
        a.archive.0.join("checkpoints.bin"),
    ];
    for (i, full) in b.bytes().iter().enumerate() {
        mix[i].extend_from_slice(&full[prefix[i].len()..]);
        fs::write(&paths[i], &mix[i]).unwrap();
    }
    assert!(matches!(
        ca.recover(&a.primary.0, 0),
        Err(Error::Book(Risk::Conflict))
    ));
    assert!(matches!(
        ca.retained_sequence(),
        Err(Error::Book(Risk::Conflict))
    ));
    assert_eq!(a.bytes(), mix);
}

#[test]
fn mandatory_policy_and_inclusive_maximum_lifetime() {
    let l = Lab::new();
    let (mut c, mut r, t, _) = fixture(l.cp.clone());
    c.policy_version = 0;
    assert!(matches!(c.create(&l.primary.0), Err(Error::Binding)));
    assert!(!l.primary.0.exists() && !l.archive.0.exists());
    c.policy_version = r.policy_version;
    r.linear_limit_ticks = 9_191_000;
    r.requested_expires_at = t + 300;
    r.linear.post_only = false;
    let d = c.create(&l.primary.0).unwrap().issue(&r, t + 5).unwrap();
    assert_eq!(d.approval.expires_at(), t + 6);
    assert_eq!(c.inspect(&l.primary.0, 1, t + 5).unwrap().latest, Some(d));
}

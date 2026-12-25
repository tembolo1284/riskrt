#![cfg(unix)]
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/packages.rs"]
mod seed;
use common::Lab;
use riskrt_crypto::collateral::{
    Error as Risk,
    durable::{Error, packages::*},
};
use seed::fixture;
use std::fs;

fn replace(l: &Lab, bytes: &[Vec<u8>; 3]) {
    fs::write(l.primary.0.join("commands.bin"), &bytes[0]).unwrap();
    fs::write(l.primary.0.join("receipts.bin"), &bytes[1]).unwrap();
    fs::write(l.archive.0.join("checkpoints.bin"), &bytes[2]).unwrap();
}

#[test]
fn freeze_is_durable_after_either_leg_and_after_expiry() {
    for count in 1..=2 {
        let l = Lab::new();
        let p = &l.primary.0;
        let (c, r, t, proof) = fixture(l.cp.clone());
        let mut w = c.create(p).unwrap();
        let a = w.issue(&r, t).unwrap().approval;
        let first = w.consume(&a, &a.instruction(Role::Spot), "S", t).unwrap();
        let second = a.instruction(Role::Linear);
        if count == 2 {
            w.record_paper_acceptance(&first, "obs", t + 1).unwrap();
            w.consume(&a, &second, "L", t + 1).unwrap();
        }
        let frozen = w.freeze(&a, t + 7).unwrap();
        let before = w.progress(t + 7).unwrap();
        assert_eq!(before.sequence, 2 * count + 1);
        let mut expected = a.reservation().after.clone();
        expected.sequence = 2;
        expected.at = t + 7;
        expected.active.as_mut().unwrap().frozen = true;
        assert_eq!(frozen.after, expected);
        drop(w);
        let saved = l.bytes();
        let mut w = c.recover(p, before.sequence).unwrap();
        assert_eq!(before, w.progress(t + 8).unwrap());
        assert_eq!(w.freeze(&a, t + 8).unwrap(), frozen);
        assert_eq!(w.issue(&r, t + 8).unwrap().status, Status::Frozen);
        assert!(matches!(
            w.consume(&a, &second, "X", t + 8),
            Err(Error::Book(Risk::Frozen))
        ));
        assert!(matches!(
            w.record_paper_acceptance(before.pending().unwrap(), "ok", t + 8),
            Err(Error::Book(Risk::Frozen))
        ));
        assert!(matches!(
            w.release_unsent(&a, &proof, t + 8),
            Err(Error::Book(Risk::Frozen))
        ));
        assert_eq!(saved, l.bytes());
    }
}

#[test]
fn same_balances_do_not_hide_rolled_back_consumption() {
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, _) = fixture(l.cp.clone());
    let mut w = c.create(p).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let old = l.bytes();
    w.consume(&a, &a.instruction(Role::Linear), "L", t + 1)
        .unwrap();
    let current = l.bytes();
    drop(w);
    let mut mixed = old.clone();
    mixed[2] = current[2].clone();
    replace(&l, &mixed);
    assert!(matches!(c.recover(p, 1), Err(Error::Rollback)));
    assert_eq!(c.retained_sequence().unwrap(), 2);
    replace(&l, &old);
    assert!(matches!(c.inspect(p, 2, t + 1), Err(Error::Rollback)));
    assert!(matches!(c.recover(p, 2), Err(Error::Rollback)));
    replace(&l, &current);
    assert_eq!(
        c.inspect(p, 2, t + 1).unwrap().balances,
        a.reservation().after
    );
    assert_eq!(c.inspect_progress(p, 2, t + 1).unwrap().sequence, 2);
}

#[test]
fn valid_frames_cannot_be_moved_between_different_approvals() {
    let (l, m) = (Lab::new(), Lab::new());
    let (c, r, t, _) = fixture(l.cp.clone());
    let (d, mut b, _, _) = fixture(m.cp.clone());
    b.linear.post_only = false;
    c.create(&l.primary.0).unwrap().issue(&r, t).unwrap();
    let mut w = d.create(&m.primary.0).unwrap();
    let a = w.issue(&b, t).unwrap().approval;
    let prefix = m.bytes();
    w.consume(&a, &a.instruction(Role::Spot), "A", t).unwrap();
    drop(w);
    let mut mix = l.bytes();
    for (i, all) in m.bytes().iter().enumerate() {
        mix[i].extend_from_slice(&all[prefix[i].len()..])
    }
    replace(&l, &mix);
    assert!(matches!(c.recover(&l.primary.0, 1), Err(Error::Diverged)));
    assert!(matches!(c.retained_sequence(), Err(Error::Diverged)));
    assert_eq!(mix, l.bytes());
}

#[test]
fn valid_acceptance_cannot_replace_different_attempt_or_time() {
    for change_time in [true, false] {
        let (l, m) = (Lab::new(), Lab::new());
        let (c, r, t, _) = fixture(l.cp.clone());
        let (d, _, _, _) = fixture(m.cp.clone());
        let mut w = c.create(&l.primary.0).unwrap();
        let a = w.issue(&r, t).unwrap().approval;
        let order = a.instruction(Role::Spot);
        if change_time {
            w.consume(&a, &order, "S", t + 1).unwrap();
        } else {
            w.consume(&a, &order, "T", t).unwrap();
        }
        drop(w);
        let mut w = d.create(&m.primary.0).unwrap();
        w.issue(&r, t).unwrap();
        let u = w.consume(&a, &order, "S", t).unwrap();
        let prefix = m.bytes();
        w.record_paper_acceptance(&u, "paper", t + 2).unwrap();
        drop(w);
        let mut mix = l.bytes();
        for (i, all) in m.bytes().iter().enumerate() {
            mix[i].extend_from_slice(&all[prefix[i].len()..])
        }
        replace(&l, &mix);
        assert!(c.recover(&l.primary.0, 0).is_err());
        assert!(c.retained_sequence().is_err());
        assert_eq!(l.bytes(), mix);
    }
}

#[test]
fn corruption_and_missing_independent_copy_refuse() {
    let l = Lab::new();
    let (c, r, t, _) = fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    w.consume(&a, &a.instruction(Role::Spot), "S", t).unwrap();
    drop(w);
    let original = l.bytes();
    for i in 0..3 {
        let mut damaged = original.clone();
        *damaged[i].last_mut().unwrap() ^= 1;
        replace(&l, &damaged);
        assert!(c.recover(&l.primary.0, 1).is_err());
        assert_eq!(l.bytes(), damaged);
    }
    replace(&l, &original);
    fs::rename(
        l.archive.0.join("checkpoints.bin"),
        l.archive.0.join("saved"),
    )
    .unwrap();
    assert!(c.recover(&l.primary.0, 1).is_err());
    assert!(!l.archive.0.join("checkpoints.bin").exists());
}

#![cfg(unix)]
#[path = "support/checkpoints.rs"]
mod common;
use common::*;
use riskrt_crypto::collateral::durable::{Checkpoint, Error};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

fn held() -> Lab {
    let l = Lab::new();
    let (o, e) = setup();
    l.cp.create(&l.primary.0, o, 1).unwrap().apply(e).unwrap();
    l
}

fn restore(l: &Lab, pair: &[Vec<u8>; 3]) {
    for (i, name) in ["commands.bin", "receipts.bin"].iter().enumerate() {
        fs::write(l.primary.0.join(name), &pair[i]).unwrap();
    }
}

#[test]
fn paired_rollback_cannot_hide_a_reservation_even_with_zero_minimum() {
    let l = Lab::new();
    let (o, e) = setup();
    let mut w = l.cp.create(&l.primary.0, o.clone(), 1).unwrap();
    let before = l.bytes();
    w.apply(e).unwrap();
    drop(w);
    restore(&l, &before);
    let saved = l.bytes();
    assert_eq!(l.cp.retained_sequence(&o, 1).unwrap(), 1);
    assert!(matches!(
        l.cp.inspect(&l.primary.0, o.clone(), 1, 0),
        Err(Error::Rollback)
    ));
    assert!(matches!(
        l.cp.recover(&l.primary.0, o, 1, 0),
        Err(Error::Rollback)
    ));
    assert_eq!(saved, l.bytes());
}

#[test]
fn missing_release_checkpoint_is_never_promoted() {
    let l = held();
    let (o, e) = setup();
    let before = l.bytes();
    l.cp.recover(&l.primary.0, o.clone(), 1, 1)
        .unwrap()
        .apply(release(&e))
        .unwrap();
    fs::write(l.archive.0.join("checkpoints.bin"), &before[2]).unwrap();
    let saved = l.bytes();
    assert_eq!(l.cp.retained_sequence(&o, 1).unwrap(), 1);
    assert!(matches!(
        l.cp.recover(&l.primary.0, o, 1, 0),
        Err(Error::Diverged)
    ));
    assert_eq!(saved, l.bytes());
}

#[test]
fn rollback_of_all_three_requires_an_external_minimum() {
    let l = held();
    let (o, e) = setup();
    let before = l.bytes();
    l.cp.recover(&l.primary.0, o.clone(), 1, 1)
        .unwrap()
        .apply(release(&e))
        .unwrap();
    restore(&l, &before);
    fs::write(l.archive.0.join("checkpoints.bin"), &before[2]).unwrap();
    assert!(matches!(
        l.cp.recover(&l.primary.0, o, 1, 2),
        Err(Error::Rollback)
    ));
}

#[test]
fn same_tip_and_same_balances_do_not_hide_a_different_prefix() {
    let (o, e) = setup();
    let build = |id: &str| {
        let l = Lab::new();
        let mut w = l.cp.create(&l.primary.0, o.clone(), 2).unwrap();
        let mut first = e.clone();
        first.package.id = id.into();
        w.apply(first.clone()).unwrap();
        w.apply(release(&first)).unwrap();
        let mut last = e.clone();
        last.sequence = 3;
        let tip = w.apply(last).unwrap();
        (l, tip)
    };
    let (a, one) = build("first-A");
    let (b, two) = build("first-B");
    assert_eq!(one, two);
    assert_ne!(a.bytes(), b.bytes());
    assert!(matches!(
        a.cp.recover(&b.primary.0, o, 2, 3),
        Err(Error::Diverged)
    ));
}

#[test]
fn history_opening_and_capacity_must_match() {
    let l = held();
    let (mut o, _) = setup();
    assert!(Checkpoint::new(&l.archive.0, 0).is_err());
    let wrong = Checkpoint::new(&l.archive.0, 74).unwrap();
    assert!(matches!(
        wrong.recover(&l.primary.0, o.clone(), 1, 0),
        Err(Error::Binding)
    ));
    assert!(matches!(l.cp.retained_sequence(&o, 2), Err(Error::Binding)));
    o.scope.account_id.push('x');
    assert!(matches!(l.cp.retained_sequence(&o, 1), Err(Error::Binding)));
    assert!(matches!(
        l.cp.inspect(&l.primary.0, o, 1, 0),
        Err(Error::Binding)
    ));
}

#[test]
fn corrupt_or_torn_checkpoints_never_get_repaired() {
    let l = held();
    let (o, _) = setup();
    let p = l.archive.0.join("checkpoints.bin");
    let original = fs::read(&p).unwrap();
    for i in [0, 8, original.len() - 1] {
        let mut bytes = original.clone();
        bytes[i] ^= 1;
        fs::write(&p, &bytes).unwrap();
        assert!(l.cp.retained_sequence(&o, 1).is_err());
        assert!(l.cp.recover(&l.primary.0, o.clone(), 1, 0).is_err());
        assert_eq!(fs::read(&p).unwrap(), bytes);
    }
    for n in [0, 7, 9, original.len() - 1] {
        fs::write(&p, &original[..n]).unwrap();
        assert!(l.cp.inspect(&l.primary.0, o.clone(), 1, 0).is_err());
        assert!(l.cp.recover(&l.primary.0, o.clone(), 1, 0).is_err());
        assert_eq!(fs::read(&p).unwrap(), &original[..n]);
    }
}

#[test]
fn missing_links_and_public_directories_are_refused() {
    let l = held();
    let (o, _) = setup();
    let p = l.archive.0.join("checkpoints.bin");
    let old = l.archive.0.join("original");
    fs::rename(&p, &old).unwrap();
    assert!(l.cp.recover(&l.primary.0, o.clone(), 1, 0).is_err());
    assert!(!p.exists());
    symlink(&old, &p).unwrap();
    assert!(matches!(
        l.cp.retained_sequence(&o, 1),
        Err(Error::UnsafePath)
    ));
    fs::remove_file(&p).unwrap();
    fs::hard_link(&old, &p).unwrap();
    assert!(matches!(
        l.cp.recover(&l.primary.0, o.clone(), 1, 0),
        Err(Error::UnsafePath)
    ));
    fs::remove_file(&old).unwrap();
    fs::set_permissions(&l.archive.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        l.cp.inspect(&l.primary.0, o, 1, 0),
        Err(Error::UnsafePath)
    ));
}

#[test]
fn creation_refuses_aliases_and_existing_retention() {
    let l = Lab::new();
    let (o, _) = setup();
    assert!(matches!(
        l.cp.create(&l.archive.0, o.clone(), 1),
        Err(Error::UnsafePath)
    ));
    assert!(!l.archive.0.exists());
    drop(l.cp.create(&l.primary.0, o.clone(), 1).unwrap());
    let fresh = Temp::new();
    assert!(l.cp.create(&fresh.0, o.clone(), 1).is_err());
    assert!(!fresh.0.exists());
    let nested = l.primary.0.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::set_permissions(&nested, fs::Permissions::from_mode(0o700)).unwrap();
    let cp = Checkpoint::new(nested, 73).unwrap();
    assert!(matches!(
        cp.inspect(&l.primary.0, o, 1, 0),
        Err(Error::UnsafePath)
    ));
}

#[test]
fn replacement_disables_the_current_writer() {
    let l = held();
    let (o, e) = setup();
    let mut w = l.cp.recover(&l.primary.0, o, 1, 1).unwrap();
    let p = l.archive.0.join("checkpoints.bin");
    let next = l.archive.0.join("replacement");
    fs::copy(&p, &next).unwrap();
    fs::rename(next, p).unwrap();
    let before = l.bytes();
    assert!(w.apply(release(&e)).is_err());
    assert!(matches!(w.view(), Err(Error::Poisoned)));
    assert!(matches!(w.apply(e), Err(Error::Poisoned)));
    assert_eq!(before, l.bytes());
}

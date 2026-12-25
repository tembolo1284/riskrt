#![cfg(unix)]
#[path = "support/pool_disk.rs"]
mod disk;
use disk::*;
use riskrt_crypto::collateral::durable::{Error, Store, inspect};
use std::{fs, os::unix::fs::symlink};

fn held() -> Temp {
    let d = Temp::new();
    let (o, e) = setup();
    Store::create(&d.0, o, 1).unwrap().apply(e).unwrap();
    d
}

#[test]
fn binding_covers_account_policy_funding_and_capacity() {
    let d = held();
    let (o, _) = setup();
    let mut a = o.clone();
    a.scope.account_id.push('2');
    let mut b = o.clone();
    b.collar_bps += 1;
    let mut c = o.clone();
    c.plan.funding.values_mut().next().unwrap().rates_ppm[0] += 1;
    let before = bytes(&d.0);
    for (opening, n) in [(a, 1), (b, 1), (c, 1), (o, 2)] {
        assert!(matches!(
            Store::recover(&d.0, opening, n, 0),
            Err(Error::Binding)
        ));
    }
    assert_eq!(before, bytes(&d.0));
}

#[test]
fn refusal_never_repairs_a_damaged_file() {
    for name in ["commands.bin", "receipts.bin"] {
        let d = held();
        let p = d.0.join(name);
        let original = fs::read(&p).unwrap();
        for i in [0, 8, original.len() - 1] {
            let mut bad = original.clone();
            bad[i] ^= 0x80;
            fs::write(&p, &bad).unwrap();
            assert!(inspect(&d.0, setup().0, 1, 0).is_err());
            assert_eq!(fs::read(&p).unwrap(), bad);
        }
        for len in [0, 7, 9, original.len() - 1, original.len() - 7] {
            fs::write(&p, &original[..len]).unwrap();
            assert!(Store::recover(&d.0, setup().0, 1, 0).is_err());
            assert_eq!(fs::read(&p).unwrap(), &original[..len]);
        }
    }
}

#[test]
fn interruption_between_syncs_fails_closed_in_both_directions() {
    let (o, e) = setup();
    for i in 0..2 {
        let d = Temp::new();
        let mut w = Store::create(&d.0, o.clone(), 1).unwrap();
        let empty = bytes(&d.0);
        w.apply(e.clone()).unwrap();
        drop(w);
        fs::write(d.0.join(["commands.bin", "receipts.bin"][i]), &empty[i]).unwrap();
        assert!(matches!(
            Store::recover(&d.0, o.clone(), 1, 0),
            Err(Error::Diverged)
        ));
    }
}

#[test]
fn paired_rollback_needs_an_independent_minimum() {
    let (o, e) = setup();
    let d = held();
    let earlier = bytes(&d.0);
    let mut w = Store::recover(&d.0, o.clone(), 1, 1).unwrap();
    w.apply(release(&e)).unwrap();
    drop(w);
    fs::write(d.0.join("commands.bin"), &earlier[0]).unwrap();
    fs::write(d.0.join("receipts.bin"), &earlier[1]).unwrap();
    assert!(matches!(
        Store::recover(&d.0, o, 1, 2),
        Err(Error::Rollback)
    ));
}

#[test]
fn individually_valid_but_unrelated_receipts_are_refused() {
    let d = held();
    let other = Temp::new();
    let (o, mut e) = setup();
    e.package.id = "foreign".into();
    Store::create(&other.0, o.clone(), 1)
        .unwrap()
        .apply(e)
        .unwrap();
    fs::copy(other.0.join("receipts.bin"), d.0.join("receipts.bin")).unwrap();
    assert!(matches!(inspect(&d.0, o, 1, 0), Err(Error::Diverged)));
}

#[test]
fn missing_or_aliased_state_is_never_created() {
    let d = held();
    let p = d.0.join("commands.bin");
    let saved = d.0.join("saved");
    fs::rename(&p, &saved).unwrap();
    assert!(Store::recover(&d.0, setup().0, 1, 0).is_err());
    assert!(!p.exists());
    symlink(&saved, &p).unwrap();
    assert!(matches!(
        inspect(&d.0, setup().0, 1, 0),
        Err(Error::UnsafePath)
    ));
    fs::remove_file(&p).unwrap();
    fs::hard_link(&saved, &p).unwrap();
    assert!(matches!(
        inspect(&d.0, setup().0, 1, 0),
        Err(Error::UnsafePath)
    ));
}

#[test]
fn replacement_while_locked_poisoned_without_release() {
    let d = held();
    let (o, e) = setup();
    let mut w = Store::recover(&d.0, o, 1, 1).unwrap();
    let p = d.0.join("commands.bin");
    let copy = d.0.join("replacement");
    fs::copy(&p, &copy).unwrap();
    fs::rename(copy, p).unwrap();
    assert!(w.apply(release(&e)).is_err());
    assert!(matches!(w.view(), Err(Error::Poisoned)));
    assert!(matches!(w.apply(e), Err(Error::Poisoned)));
}

#[test]
fn unsafe_permissions_and_extra_frames_block_recovery() {
    use std::os::unix::fs::PermissionsExt;
    let d = held();
    fs::set_permissions(&d.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        inspect(&d.0, setup().0, 1, 0),
        Err(Error::UnsafePath)
    ));
    fs::set_permissions(&d.0, fs::Permissions::from_mode(0o700)).unwrap();
    let p = d.0.join("commands.bin");
    let mut v = fs::read(&p).unwrap();
    v.extend_from_slice(&u32::MAX.to_le_bytes());
    fs::write(&p, &v).unwrap();
    assert!(Store::recover(&d.0, setup().0, 1, 0).is_err());
}

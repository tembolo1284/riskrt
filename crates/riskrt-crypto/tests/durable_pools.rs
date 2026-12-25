#![cfg(unix)]
#[path = "support/pool_disk.rs"]
mod disk;
use disk::*;
use riskrt_crypto::USD_ATOMS_PER_CENT as C;
use riskrt_crypto::collateral::{
    Action, Error as Risk,
    durable::{Error, Store, inspect},
};
use riskrt_crypto::ledger::durable::DurableLedgerError as Io;
use std::fs;

#[test]
fn restart_and_duplicates_are_exact() {
    let d = Temp::new();
    let (o, e) = setup();
    let mut w = Store::create(&d.0, o.clone(), 2).unwrap();
    let first = w.apply(e.clone()).unwrap();
    drop(w);
    let saved = bytes(&d.0);
    let mut w = Store::recover(&d.0, o.clone(), 2, 1).unwrap();
    assert_eq!(w.apply(e.clone()).unwrap(), first);
    assert_eq!(bytes(&d.0), saved);
    let close = w.apply(release(&e)).unwrap();
    assert_eq!(close.after.cash_free_atoms, 100_000 * C);
    assert_eq!(close.after.collateral_free_atoms, 19_500 * C);
    drop(w);
    let mut w = Store::recover(&d.0, o, 2, 2).unwrap();
    let saved = bytes(&d.0);
    assert_eq!(w.apply(e.clone()).unwrap(), first);
    assert_eq!(w.apply(release(&e)).unwrap(), close);
    assert_eq!(w.view().unwrap(), &close.after);
    assert_eq!(saved, bytes(&d.0));
}

#[test]
fn competing_writer_and_inspector_are_blocked() {
    let d = Temp::new();
    let (o, _) = setup();
    let w = Store::create(&d.0, o.clone(), 1).unwrap();
    assert!(matches!(
        Store::recover(&d.0, o.clone(), 1, 0),
        Err(Error::Disk(Io::LockBusy))
    ));
    assert!(matches!(
        inspect(&d.0, o.clone(), 1, 0),
        Err(Error::Disk(Io::LockBusy))
    ));
    assert!(Store::create(&d.0, o.clone(), 1).is_err());
    let before = w.view().unwrap().clone();
    drop(w);
    let saved = bytes(&d.0);
    let f = fs::File::open(d.0.join("commands.bin")).unwrap();
    f.try_lock_shared().unwrap();
    assert_eq!(inspect(&d.0, o.clone(), 1, 0).unwrap(), before);
    assert!(matches!(
        Store::recover(&d.0, o, 1, 0),
        Err(Error::Disk(Io::LockBusy))
    ));
    assert_eq!(bytes(&d.0), saved);
}

#[test]
fn frozen_package_cannot_expire_or_release() {
    let d = Temp::new();
    let (o, e) = setup();
    let mut w = Store::create(&d.0, o.clone(), 1).unwrap();
    w.apply(e.clone()).unwrap();
    let mut freeze = release(&e);
    freeze.action = Action::Freeze;
    w.apply(freeze).unwrap();
    drop(w);
    let mut w = Store::recover(&d.0, o, 1, 2).unwrap();
    let mut close = release(&e);
    close.sequence = 3;
    close.at = u64::MAX;
    let saved = bytes(&d.0);
    assert!(matches!(w.apply(close), Err(Error::Book(Risk::Frozen))));
    assert!(w.view().unwrap().active.as_ref().unwrap().frozen);
    assert_eq!(saved, bytes(&d.0));
}

#[test]
fn semantic_refusal_does_not_poison_the_writer() {
    let d = Temp::new();
    let (o, e) = setup();
    let mut w = Store::create(&d.0, o, 1).unwrap();
    let saved = bytes(&d.0);
    let mut bad = e.clone();
    bad.package.spot_limit_ticks = 0;
    assert!(matches!(w.apply(bad), Err(Error::Book(Risk::Price))));
    assert_eq!(saved, bytes(&d.0));
    w.apply(e.clone()).unwrap();
    let saved = bytes(&d.0);
    let mut conflict = e;
    conflict.package.id.push('x');
    assert!(matches!(
        w.apply(conflict),
        Err(Error::Book(Risk::Conflict))
    ));
    assert_eq!(saved, bytes(&d.0));
}

#[test]
fn identical_inputs_yield_identical_files() {
    let (o, e) = setup();
    let run = || {
        let d = Temp::new();
        let mut w = Store::create(&d.0, o.clone(), 1).unwrap();
        w.apply(e.clone()).unwrap();
        w.apply(release(&e)).unwrap();
        bytes(&d.0)
    };
    assert_eq!(run(), run());
}

#[test]
fn multiple_header_frames_round_trip() {
    let d = Temp::new();
    let (mut o, e) = setup();
    let f = o.plan.funding.values_mut().next().unwrap();
    f.interval_seconds = 60;
    f.first_at = e.at + 60;
    f.rates_ppm = vec![0; 1440];
    let mut w = Store::create(&d.0, o.clone(), 1).unwrap();
    w.apply(e).unwrap();
    let want = w.view().unwrap().clone();
    drop(w);
    assert!(bytes(&d.0)[0].len() > 4096);
    assert_eq!(inspect(&d.0, o, 1, 1).unwrap(), want);
}

#[test]
fn inventory_is_unavailable_across_restart() {
    let d = Temp::new();
    let (mut o, mut e) = setup();
    let spot = o.snapshot.spot.get_mut(&e.package.change.asset).unwrap();
    spot.position_lots = 1_000_000;
    spot.available_lots = 1_000_000;
    e.package.change.spot_lots_delta = -1_000_000;
    e.package.change.contracts_delta = 1;
    o.basis_limits.max_abs_net_delta_cents = 180_000;
    Store::create(&d.0, o.clone(), 1)
        .unwrap()
        .apply(e.clone())
        .unwrap();
    let mut w = Store::recover(&d.0, o, 1, 1).unwrap();
    let asset = e.package.change.asset;
    assert_eq!(w.view().unwrap().free_lots[&asset], 0);
    w.apply(release(&e)).unwrap();
    assert_eq!(w.view().unwrap().free_lots[&asset], 1_000_000);
}

#[test]
fn recovered_identities_cannot_be_reused() {
    let d = Temp::new();
    let (o, mut e) = setup();
    let mut w = Store::create(&d.0, o.clone(), 2).unwrap();
    w.apply(e.clone()).unwrap();
    w.apply(release(&e)).unwrap();
    drop(w);
    let mut w = Store::recover(&d.0, o, 2, 2).unwrap();
    e.sequence = 3;
    assert!(matches!(
        w.apply(e.clone()),
        Err(Error::Book(Risk::Duplicate))
    ));
    e.package.id.push('x');
    w.apply(e.clone()).unwrap();
    assert!(matches!(
        w.apply(release(&e)),
        Err(Error::Book(Risk::Duplicate))
    ));
    assert_eq!(w.view().unwrap().sequence, 3);
}

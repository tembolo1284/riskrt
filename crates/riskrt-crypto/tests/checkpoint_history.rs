#![cfg(unix)]
#[path = "support/checkpoints.rs"]
mod common;
use common::*;
use riskrt_crypto::USD_ATOMS_PER_CENT as C;
use riskrt_crypto::collateral::{
    Action, Error as Risk,
    durable::{Checkpoint, Error, Store, inspect},
};
use riskrt_crypto::ledger::durable::DurableLedgerError as Io;
use std::fs;

#[test]
fn restart_keeps_holds_and_original_duplicate_receipts() {
    let l = Lab::new();
    let p = &l.primary.0;
    let (o, e) = setup();
    let mut w = l.cp.create(p, o.clone(), 2).unwrap();
    let first = w.apply(e.clone()).unwrap();
    drop(w);
    let saved = l.bytes();
    assert_eq!(l.cp.retained_sequence(&o, 2).unwrap(), 1);
    assert_eq!(l.cp.inspect(p, o.clone(), 2, 1).unwrap(), first.after);
    let mut w = l.cp.recover(p, o.clone(), 2, 1).unwrap();
    assert_eq!(w.apply(e.clone()).unwrap(), first);
    assert_eq!(saved, l.bytes());
    let close = w.apply(release(&e)).unwrap();
    drop(w);
    let saved = l.bytes();
    let mut w = l.cp.recover(p, o, 2, 2).unwrap();
    assert_eq!(w.apply(e.clone()).unwrap(), first);
    assert_eq!(w.apply(release(&e)).unwrap(), close);
    assert_eq!(w.view().unwrap().cash_free_atoms, 100_000 * C);
    assert_eq!(w.view().unwrap().collateral_free_atoms, 19_500 * C);
    assert_eq!(saved, l.bytes());
}

#[test]
fn restored_backup_must_match_and_preserve_freeze() {
    let l = Lab::new();
    let (o, e) = setup();
    let mut w = l.cp.create(&l.primary.0, o.clone(), 1).unwrap();
    w.apply(e.clone()).unwrap();
    let mut freeze = release(&e);
    freeze.action = Action::Freeze;
    w.apply(freeze).unwrap();
    drop(w);
    let backup = Temp::new();
    fs::rename(&l.primary.0, &backup.0).unwrap();
    assert_eq!(l.cp.retained_sequence(&o, 1).unwrap(), 2);
    assert!(l.cp.recover(&l.primary.0, o.clone(), 1, 2).is_err());
    assert!(!l.primary.0.exists());
    let v = l.cp.inspect(&backup.0, o.clone(), 1, 2).unwrap();
    assert!(v.active.unwrap().frozen);
    let mut w = l.cp.recover(&backup.0, o, 1, 2).unwrap();
    let mut close = release(&e);
    close.sequence = 3;
    close.at = u64::MAX;
    assert!(matches!(w.apply(close), Err(Error::Book(Risk::Frozen))));
}

#[test]
fn retained_sell_inventory_is_unavailable() {
    let l = Lab::new();
    let (mut o, mut e) = setup();
    let a = e.package.change.asset;
    let s = o.snapshot.spot.get_mut(&a).unwrap();
    s.position_lots = 1_000_000;
    s.available_lots = 1_000_000;
    e.package.change.spot_lots_delta = -1_000_000;
    e.package.change.contracts_delta = 1;
    o.basis_limits.max_abs_net_delta_cents = 180_000;
    l.cp.create(&l.primary.0, o.clone(), 1)
        .unwrap()
        .apply(e.clone())
        .unwrap();
    let mut w = l.cp.recover(&l.primary.0, o, 1, 1).unwrap();
    assert_eq!(w.view().unwrap().free_lots[&a], 0);
    assert_eq!(w.apply(release(&e)).unwrap().after.free_lots[&a], 1_000_000);
}

#[test]
fn legacy_readers_cannot_bypass_retention() {
    let l = Lab::new();
    let (o, _) = setup();
    let p = &l.primary.0;
    drop(l.cp.create(p, o.clone(), 1).unwrap());
    assert!(matches!(
        Store::recover(p, o.clone(), 1, 0),
        Err(Error::Disk(Io::BadMagic))
    ));
    assert!(matches!(
        inspect(p, o.clone(), 1, 0),
        Err(Error::Disk(Io::BadMagic))
    ));
    let old = Temp::new();
    drop(Store::create(&old.0, o.clone(), 1).unwrap());
    assert!(matches!(
        l.cp.recover(&old.0, o, 1, 0),
        Err(Error::Disk(Io::BadMagic))
    ));
}

#[test]
fn deterministic_across_directories_and_large_openings() {
    let (mut o, e) = setup();
    let f = o.plan.funding.values_mut().next().unwrap();
    f.interval_seconds = 60;
    f.first_at = e.at + 60;
    f.rates_ppm = vec![0; 1440];
    let run = || {
        let l = Lab::new();
        let mut w = l.cp.create(&l.primary.0, o.clone(), 1).unwrap();
        w.apply(e.clone()).unwrap();
        drop(w);
        assert_eq!(l.cp.retained_sequence(&o, 1).unwrap(), 1);
        assert!(l.bytes()[2].len() > 4096);
        l.bytes()
    };
    assert_eq!(run(), run());
}

#[test]
fn retained_history_has_exclusive_ownership() {
    let l = Lab::new();
    let (o, _) = setup();
    let w = l.cp.create(&l.primary.0, o.clone(), 1).unwrap();
    assert!(matches!(
        l.cp.retained_sequence(&o, 1),
        Err(Error::Disk(Io::LockBusy))
    ));
    drop(w);
    let log = fs::File::open(l.archive.0.join("checkpoints.bin")).unwrap();
    log.try_lock_shared().unwrap();
    assert!(matches!(
        l.cp.recover(&l.primary.0, o.clone(), 1, 0),
        Err(Error::Disk(Io::LockBusy))
    ));
    assert_eq!(l.cp.inspect(&l.primary.0, o, 1, 0).unwrap().sequence, 0);
}

#[test]
fn rejected_commands_do_not_advance_any_stream() {
    let l = Lab::new();
    let (o, e) = setup();
    let mut w = l.cp.create(&l.primary.0, o.clone(), 1).unwrap();
    let before = l.bytes();
    let mut bad = e.clone();
    bad.package.spot_limit_ticks = 0;
    assert!(matches!(w.apply(bad), Err(Error::Book(Risk::Price))));
    assert_eq!(l.bytes(), before);
    w.apply(e).unwrap();
    drop(w);
    assert_eq!(l.cp.retained_sequence(&o, 1).unwrap(), 1);
    let wrong = Checkpoint::new(&l.archive.0, 74).unwrap();
    assert!(matches!(
        wrong.retained_sequence(&o, 1),
        Err(Error::Binding)
    ));
}

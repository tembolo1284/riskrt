#![cfg(unix)]
#[path = "support/pool_disk.rs"]
mod disk;
use disk::*;
use riskrt_crypto::USD_ATOMS_PER_CENT as C;
use riskrt_crypto::collateral::durable::{Error, Store};
use riskrt_crypto::ledger::durable::DurableLedgerError as Io;
use std::{
    fs,
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

// Fork can briefly inherit other tests' file locks until exec.
// Keep subprocess tests in this binary and serialize the parents.
static PROCESS: Mutex<()> = Mutex::new(());

#[test]
fn killed_writer_recovers_full_hold() {
    let _guard = PROCESS.lock().unwrap();
    let (o, e) = setup();
    if let Some(path) = std::env::var_os("RISKRT_8B_TEST_CHILD") {
        let mut w = Store::create(&path, o, 1).unwrap();
        w.apply(e).unwrap();
        fs::write(std::path::Path::new(&path).join("ready"), b"ok").unwrap();
        thread::sleep(Duration::from_secs(30));
        panic!("parent did not kill child");
    }
    let d = Temp::new();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "killed_writer_recovers_full_hold"])
        .env("RISKRT_8B_TEST_CHILD", &d.0)
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !d.0.join("ready").exists() && start.elapsed() < Duration::from_secs(10) {
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10));
    }
    let busy = matches!(
        Store::recover(&d.0, o.clone(), 1, 1),
        Err(Error::Disk(Io::LockBusy))
    );
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(busy && d.0.join("ready").exists());
    let mut w = Store::recover(&d.0, o, 1, 1).unwrap();
    let v = w.view().unwrap();
    assert_eq!(
        (v.cash_free_atoms, v.collateral_free_atoms),
        (9_100 * C, 87 * C)
    );
    let h = v.active.as_ref().unwrap();
    assert_eq!(
        (h.purchase_atoms + h.fee_atoms, h.extra_collateral_atoms),
        (90_900 * C, 19_413 * C)
    );
    let before = bytes(&d.0);
    w.apply(e).unwrap();
    assert_eq!(before, bytes(&d.0));
}

#[cfg(target_os = "linux")]
#[test]
fn short_receipt_write_disables_writer() {
    let _guard = PROCESS.lock().unwrap();
    let (o, e) = setup();
    if let Some(path) = std::env::var_os("RISKRT_8B_SHORT_CHILD") {
        let mut w = Store::create(path, o, 1).unwrap();
        assert!(matches!(w.apply(e.clone()), Err(Error::Disk(Io::Io(_)))));
        assert!(matches!(w.view(), Err(Error::Poisoned)));
        assert!(matches!(w.apply(release(&e)), Err(Error::Poisoned)));
        return;
    }
    // The fixture's first command fits in 1 KiB. Its receipt does not.
    let d = Temp::new();
    let limit =
        r#"trap '' XFSZ && ulimit -Sf 1 && exec "$1" --exact short_receipt_write_disables_writer"#;
    let child = Command::new("bash")
        .args(["-c", limit, "child"])
        .arg(std::env::current_exe().unwrap())
        .env_remove("POSIXLY_CORRECT")
        .env_remove("BASH_ENV")
        .env("RISKRT_8B_SHORT_CHILD", &d.0)
        .output()
        .unwrap();
    assert!(child.status.success(), "{child:?}");
    let actual = bytes(&d.0);
    let control = Temp::new();
    Store::create(&control.0, o.clone(), 1)
        .unwrap()
        .apply(e)
        .unwrap();
    let complete = bytes(&control.0);
    assert_eq!(actual[0], complete[0]);
    assert_eq!(actual[1], &complete[1][..1024]);
    assert!(matches!(
        Store::recover(&d.0, o, 1, 0),
        Err(Error::Disk(Io::TruncatedFrame))
    ));
    assert_eq!(bytes(&d.0), actual);
}

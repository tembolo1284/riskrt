#![cfg(target_os = "linux")]
#[path = "support/checkpoints.rs"]
mod common;
use common::*;
use riskrt_crypto::collateral::{
    Action, Error as Risk,
    durable::{Checkpoint, Error},
};
use riskrt_crypto::ledger::durable::DurableLedgerError as Io;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

// Keep forks out of concurrent lock tests.
static SERIAL: Mutex<()> = Mutex::new(());

fn child_paths() -> Option<(PathBuf, Checkpoint)> {
    let path = std::env::var_os("RISKRT_CP_PRIMARY")?;
    let retained = std::env::var_os("RISKRT_CP_RETAINED").unwrap();
    Some((path.into(), Checkpoint::new(retained, 73).unwrap()))
}

#[test]
fn kill_after_freeze_preserves_both_holds() {
    let _guard = SERIAL.lock().unwrap();
    let (o, e) = setup();
    if let Some((p, cp)) = child_paths() {
        let mut w = cp.create(&p, o, 1).unwrap();
        w.apply(e.clone()).unwrap();
        let mut freeze = release(&e);
        freeze.action = Action::Freeze;
        w.apply(freeze).unwrap();
        fs::write(p.join("ready"), b"ok").unwrap();
        thread::sleep(Duration::from_secs(30));
        panic!("parent did not kill writer");
    }
    let l = Lab::new();
    let p = &l.primary.0;
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "kill_after_freeze_preserves_both_holds"])
        .env("RISKRT_CP_PRIMARY", p)
        .env("RISKRT_CP_RETAINED", &l.archive.0)
        .spawn()
        .unwrap();
    let now = Instant::now();
    while !p.join("ready").exists() && now.elapsed() < Duration::from_secs(10) {
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10));
    }
    let busy = matches!(
        l.cp.retained_sequence(&o, 1),
        Err(Error::Disk(Io::LockBusy))
    );
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(busy && p.join("ready").exists());
    assert_eq!(l.cp.retained_sequence(&o, 1).unwrap(), 2);
    let before = l.bytes();
    let mut w = l.cp.recover(p, o, 1, 2).unwrap();
    let h = w.view().unwrap().active.as_ref().unwrap();
    assert!(h.frozen && h.purchase_atoms > 0 && h.extra_collateral_atoms > 0);
    let mut close = release(&e);
    close.sequence = 3;
    assert!(matches!(w.apply(close), Err(Error::Book(Risk::Frozen))));
    assert_eq!(l.bytes(), before);
}

#[test]
fn partial_checkpoint_after_synced_release_disables_writer() {
    let _guard = SERIAL.lock().unwrap();
    let (o, e) = setup();
    if let Some((p, cp)) = child_paths() {
        let mut w = cp.create(p, o, 1).unwrap();
        w.apply(e.clone()).unwrap();
        assert!(matches!(w.apply(release(&e)), Err(Error::Disk(Io::Io(_)))));
        assert!(matches!(w.view(), Err(Error::Poisoned)));
        assert!(matches!(w.apply(e), Err(Error::Poisoned)));
        return;
    }
    let control = Lab::new();
    let mut w = control.cp.create(&control.primary.0, o.clone(), 1).unwrap();
    w.apply(e.clone()).unwrap();
    w.apply(release(&e)).unwrap();
    drop(w);
    let expected = control.bytes();
    // The checkpoint carries four additional bytes per command.
    let limit = expected[2].len() - 2;
    assert!(limit > expected[1].len() && limit > expected[0].len());
    let l = Lab::new();
    let script = r#"trap '' XFSZ && exec prlimit --fsize="$1" -- "$2" --exact partial_checkpoint_after_synced_release_disables_writer"#;
    let child = Command::new("bash")
        .args(["-c", script, "child"])
        .arg(limit.to_string())
        .arg(std::env::current_exe().unwrap())
        .env_remove("BASH_ENV")
        .env("RISKRT_CP_PRIMARY", &l.primary.0)
        .env("RISKRT_CP_RETAINED", &l.archive.0)
        .output()
        .unwrap();
    assert!(child.status.success(), "{child:?}");
    let saved = l.bytes();
    assert_eq!(saved[..2], expected[..2]);
    assert_eq!(saved[2], &expected[2][..limit]);
    assert!(matches!(
        l.cp.recover(&l.primary.0, o, 1, 1),
        Err(Error::Disk(Io::TruncatedFrame))
    ));
    assert_eq!(l.bytes(), saved);
}

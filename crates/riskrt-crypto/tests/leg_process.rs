#![cfg(target_os = "linux")]
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/packages.rs"]
mod seed;
use common::Lab;
use riskrt_crypto::collateral::durable::Checkpoint;
use riskrt_crypto::collateral::{
    Error as Risk,
    durable::{Error, packages::*},
};
use riskrt_crypto::ledger::durable::DurableLedgerError as Io;
use seed::fixture;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

static SERIAL: Mutex<()> = Mutex::new(());
fn child_paths() -> Option<(PathBuf, Checkpoint)> {
    let p = std::env::var_os("RISKRT_LEG_BOOK")?;
    Some((
        p.into(),
        Checkpoint::new(std::env::var_os("RISKRT_LEG_KEEP").unwrap(), 73).unwrap(),
    ))
}

#[test]
fn killed_before_delivery_cannot_consume_twice() {
    let _guard = SERIAL.lock().unwrap();
    if let Some((p, cp)) = child_paths() {
        let (c, r, t, _) = fixture(cp);
        let mut w = c.create(&p).unwrap();
        let a = w.issue(&r, t).unwrap().approval;
        w.consume(&a, &a.instruction(Role::Spot), "S", t + 1)
            .unwrap();
        fs::write(p.join("ready"), b"ok").unwrap();
        thread::sleep(Duration::from_secs(30));
        panic!("writer was not killed");
    }
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, proof) = fixture(l.cp.clone());
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "killed_before_delivery_cannot_consume_twice"])
        .env("RISKRT_LEG_BOOK", p)
        .env("RISKRT_LEG_KEEP", &l.archive.0)
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !p.join("ready").exists() && start.elapsed() < Duration::from_secs(10) {
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10));
    }
    let busy = matches!(c.recover(p, 0), Err(Error::Disk(Io::LockBusy)))
        && matches!(c.retained_sequence(), Err(Error::Disk(Io::LockBusy)));
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(busy && p.join("ready").exists());
    let saved = l.bytes();
    let mut w = c.recover(p, 2).unwrap();
    let a = w.issue(&r, t + 2).unwrap().approval;
    let progress = w.progress(t + 2).unwrap();
    assert_eq!(progress.pending().unwrap().attempt_id, "S");
    assert!(matches!(
        w.consume(&a, &a.instruction(Role::Spot), "S", t + 2),
        Err(Error::Book(Risk::Duplicate))
    ));
    assert!(matches!(
        w.consume(&a, &a.instruction(Role::Linear), "L", t + 2),
        Err(Error::Book(Risk::Active))
    ));
    assert!(matches!(
        w.release_unsent(&a, &proof, t + 2),
        Err(Error::Book(Risk::Active))
    ));
    assert_eq!(w.snapshot(t + 2).unwrap().balances, a.reservation().after);
    assert_eq!(l.bytes(), saved);
}

#[test]
fn torn_leg_or_evidence_disables_writer() {
    let _guard = SERIAL.lock().unwrap();
    if let Some((p, cp)) = child_paths() {
        let (c, r, t, _) = fixture(cp);
        let mut w = c.create(p).unwrap();
        let a = w.issue(&r, t).unwrap().approval;
        let order = a.instruction(Role::Spot);
        let result = if std::env::var("RISKRT_LEG_OP").unwrap() == "ack" {
            let u = w.consume(&a, &order, "S", t + 1).unwrap();
            w.record_paper_acceptance(&u, "ack", t + 2).map(|_| ())
        } else {
            w.consume(&a, &order, "S", t + 1).map(|_| ())
        };
        assert!(matches!(result, Err(Error::Disk(Io::Io(_)))));
        assert!(matches!(w.progress(t + 2), Err(Error::Poisoned)));
        assert!(matches!(w.snapshot(t + 2), Err(Error::Poisoned)));
        assert!(matches!(
            w.consume(&a, &order, "S", t + 2),
            Err(Error::Poisoned)
        ));
        return;
    }
    let control = Lab::new();
    let (c, r, t, _) = fixture(control.cp.clone());
    let mut w = c.create(&control.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let u = w
        .consume(&a, &a.instruction(Role::Spot), "S", t + 1)
        .unwrap();
    let used = control.bytes();
    w.record_paper_acceptance(&u, "ack", t + 2).unwrap();
    drop(w);
    let script = r#"trap '' XFSZ && exec prlimit --fsize="$1" -- "$2" --exact torn_leg_or_evidence_disables_writer"#;
    for (op, expected) in [("use", used), ("ack", control.bytes())] {
        for i in 0..3 {
            let l = Lab::new();
            let limit = expected[i].len() - 2;
            let result = Command::new("bash")
                .args(["-c", script, "child"])
                .arg(limit.to_string())
                .arg(std::env::current_exe().unwrap())
                .env_remove("BASH_ENV")
                .env("RISKRT_LEG_BOOK", &l.primary.0)
                .env("RISKRT_LEG_KEEP", &l.archive.0)
                .env("RISKRT_LEG_OP", op)
                .output()
                .unwrap();
            assert!(result.status.success(), "{op} {i} {result:?}");
            let saved = l.bytes();
            assert_eq!(saved[..i], expected[..i]);
            assert_eq!(saved[i], &expected[i][..limit]);
            let (cfg, _, _, _) = fixture(l.cp.clone());
            assert!(matches!(
                cfg.recover(&l.primary.0, 0),
                Err(Error::Disk(Io::TruncatedFrame))
            ));
            assert_eq!(saved, l.bytes());
        }
    }
}

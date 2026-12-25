#![cfg(target_os = "linux")]
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/packages.rs"]
mod support;
use common::Lab;
use riskrt_crypto::collateral::durable::{Checkpoint, Error, packages::Status};
use riskrt_crypto::ledger::durable::DurableLedgerError as Io;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use support::fixture;

static SERIAL: Mutex<()> = Mutex::new(());
fn paths() -> Option<(PathBuf, Checkpoint)> {
    let p = std::env::var_os("P9_CHILD_BOOK")?;
    Some((
        p.into(),
        Checkpoint::new(std::env::var_os("P9_CHILD_ARCHIVE").unwrap(), 73).unwrap(),
    ))
}
fn child<'a>(cmd: &'a mut Command, l: &Lab) -> &'a mut Command {
    cmd.env("P9_CHILD_BOOK", &l.primary.0)
        .env("P9_CHILD_ARCHIVE", &l.archive.0)
}

#[test]
fn killed_after_issuance_recovers_original() {
    let _guard = SERIAL.lock().unwrap();
    if let Some((p, cp)) = paths() {
        let (c, r, t, _) = fixture(cp);
        let mut w = c.create(&p).unwrap();
        w.issue(&r, t).unwrap();
        fs::write(p.join("ready"), b"ok").unwrap();
        thread::sleep(Duration::from_secs(30));
        panic!("writer still running");
    }
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, _) = fixture(l.cp.clone());
    let mut proc = child(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "killed_after_issuance_recovers_original"]),
        &l,
    )
    .spawn()
    .unwrap();
    let start = Instant::now();
    while !p.join("ready").exists() && start.elapsed() < Duration::from_secs(10) {
        assert!(proc.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10));
    }
    let busy = matches!(c.recover(p, 0), Err(Error::Disk(Io::LockBusy)))
        && matches!(c.retained_sequence(), Err(Error::Disk(Io::LockBusy)));
    proc.kill().unwrap();
    assert!(!proc.wait().unwrap().success());
    assert!(busy && p.join("ready").exists());
    let saved = l.bytes();
    let mut w = c.recover(p, 1).unwrap();
    let d = w.issue(&r, t + 1).unwrap();
    assert_eq!(d.approval.id(), (73, 1));
    assert_eq!(d.approval.reservation().event.at, t);
    assert_eq!(d.status, Status::Reserved);
    assert_eq!(
        w.snapshot(t + 1).unwrap().balances,
        d.approval.reservation().after
    );
    assert_eq!(saved, l.bytes());
}

#[test]
fn torn_approval_is_never_returned() {
    let _guard = SERIAL.lock().unwrap();
    if let Some((p, cp)) = paths() {
        let (c, r, t, _) = fixture(cp);
        let mut w = c.create(p).unwrap();
        assert!(matches!(w.issue(&r, t), Err(Error::Disk(Io::Io(_)))));
        assert!(matches!(w.snapshot(t), Err(Error::Poisoned)));
        assert!(matches!(w.issue(&r, t), Err(Error::Poisoned)));
        return;
    }
    let control = Lab::new();
    let (c, r, t, _) = fixture(control.cp.clone());
    c.create(&control.primary.0).unwrap().issue(&r, t).unwrap();
    let expected = control.bytes();
    // Stop two bytes before completion of each successive stream.
    for i in 0..3 {
        let limit = expected[i].len() - 2;
        let l = Lab::new();
        let script = r#"trap '' XFSZ && exec prlimit --fsize="$1" -- "$2" --exact torn_approval_is_never_returned"#;
        let result = child(
            Command::new("bash")
                .args(["-c", script, "child"])
                .arg(limit.to_string())
                .arg(std::env::current_exe().unwrap())
                .env_remove("BASH_ENV"),
            &l,
        )
        .output()
        .unwrap();
        assert!(result.status.success(), "{result:?}");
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

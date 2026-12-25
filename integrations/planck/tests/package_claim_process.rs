#![cfg(target_os = "linux")]
#[path = "../../../crates/riskrt-crypto/tests/support/checkpoints.rs"]
mod common;
#[path = "claims/fixture.rs"]
mod fixture;
#[path = "../../../crates/riskrt-crypto/tests/support/packages.rs"]
mod seed;
#[path = "claims/venue.rs"]
mod venue;
use fixture::Lab;
use pauli_planck::{ClientIds, OrderRegistry, PaperClaims, PaperPlan, ReportJournal};
use riskrt_crypto::collateral::durable::packages::{
    Config, Request,
    Role::{self, Linear, Spot},
};
use riskrt_planck::package::{Channel, Desk, Route, client_id};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[test]
fn killed_after_acceptance_replays_without_another_plan() {
    use riskrt_crypto::collateral::durable::Checkpoint;
    use std::{
        env,
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    if let Some(primary) = env::var_os("RISKRT_PAIR_CHILD") {
        let p = Path::new(&primary);
        let cp = Checkpoint::new(env::var_os("PAIR_KEEP").unwrap(), 73).unwrap();
        let (cfg, r, route) = Lab::inputs(cp, env::var("PAIR_TIME").unwrap().parse().unwrap());
        let root = PathBuf::from(env::var_os("PAIR_INPUT").unwrap());
        let desk = Desk::new(cfg, route, r, &root).unwrap();
        let mut child = desk.recover(p, 2).unwrap();
        let receipt = child.record(Spot).unwrap();
        fs::write(p.join("recorded"), receipt.reference).unwrap();
        fs::rename(p.join("recorded"), p.join("ready")).unwrap();
        thread::sleep(Duration::from_secs(30));
        panic!("Expected SIGKILL");
    }
    let l = Lab::new();
    let d = l.desk();
    let p = l.primary();
    let mut b = d.create(p).unwrap();
    let a = b.issue().unwrap().approval;
    l.send(Spot, b.consume(&a, Spot, 5000).unwrap(), Some(10));
    drop(b);
    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "killed_after_acceptance_replays_without_another_plan",
        ])
        .env("RISKRT_PAIR_CHILD", p)
        .env("PAIR_KEEP", &l.risk.archive.0)
        .env("PAIR_INPUT", &l.source.0)
        .env("PAIR_TIME", l.r.proposed_at.to_string())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !p.join("ready").exists() && start.elapsed() < Duration::from_secs(10) {
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10))
    }
    let busy = d.recover(p, 3).is_err();
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(busy);
    let saved = l.risk.bytes();
    let mut b = d.recover(p, 3).unwrap();
    assert_eq!(
        b.record(Spot).unwrap().reference,
        fs::read_to_string(p.join("ready")).unwrap()
    );
    assert!(b.consume(&a, Spot, 5000).is_err());
    assert_eq!(l.risk.bytes(), saved);
    assert_eq!(b.snapshot().unwrap().balances, a.reservation().after);
}

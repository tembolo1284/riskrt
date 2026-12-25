#![cfg(unix)]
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
    Status,
};
use riskrt_planck::package::{Channel, Desk, Error, Route, client_id};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[test]
fn both_directions_replay_the_same_receipts_and_keep_the_entire_hold() {
    for (first, second) in [(Spot, Linear), (Linear, Spot)] {
        let l = Lab::new();
        let d = l.desk();
        let p = l.primary();
        let mut b = d.create(p).unwrap();
        let a = b.issue().unwrap().approval;
        let hold = b.snapshot().unwrap().balances;
        for (i, role) in [first, second].into_iter().enumerate() {
            let n = 2 + i as u64 * 2;
            let plan = b.consume(&a, role, 5000).unwrap();
            let progress = b.progress().unwrap();
            assert_eq!(progress.sequence, n);
            assert_eq!(progress.pending().unwrap().attempt_id, plan.digest());
            assert!(b.consume(&a, role, 5000).is_err());
            assert!(matches!(b.record(role), Err(Error::Unresolved)));
            l.send(role, plan, Some(101 + n));
            drop(b);
            b = d.recover(p, n).unwrap();
            assert_eq!(b.progress().unwrap(), progress);
            let accepted = b.record(role).unwrap();
            assert_eq!(accepted.sequence, n + 1);
            let bytes = l.risk.bytes();
            drop(b);
            assert_eq!(d.retained_sequence().unwrap(), n + 1);
            b = d.recover(p, n + 1).unwrap();
            assert_eq!(b.record(role).unwrap(), accepted);
            assert!(b.release_unsent(&a, "not-sent").is_err());
            assert_eq!(b.snapshot().unwrap().balances, hold);
            assert_eq!(l.risk.bytes(), bytes);
        }
        assert!(b.progress().unwrap().pending().is_none());
        drop(b);
        assert!(d.recover(p, 6).is_err());
        assert!(l.cfg.recover(p, 0).is_err());
        assert!(l.cfg.retained_sequence().is_err());
        assert_eq!(d.inspect(p, 5).unwrap().balances, hold);
    }
}

#[test]
fn unsent_can_release_with_external_proof() {
    let l = Lab::new();
    let d = l.desk();
    let mut b = d.create(l.primary()).unwrap();
    let a = b.issue().unwrap().approval;
    assert!(matches!(b.consume(&a, Spot, 30000), Err(Error::Clock)));
    b.release_unsent(&a, "verified-unused").unwrap();
    assert_eq!(b.issue().unwrap().status, Status::Released);
    assert!(b.consume(&a, Linear, 5000).is_err());
}

#[path = "claims/refusals.rs"]
mod refusals;

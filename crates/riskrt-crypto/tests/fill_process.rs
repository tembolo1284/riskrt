#![cfg(target_os = "linux")]
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/packages.rs"]
mod seed;
use common::Lab;
use riskrt_crypto::{
    USD_ATOMS_PER_DOLLAR as USD,
    collateral::durable::{Checkpoint, Error, packages::*},
    ledger::durable::DurableLedgerError as Io,
};
use std::{
    env, fs,
    path::Path,
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
static SERIAL: Mutex<()> = Mutex::new(());

fn setup(c: &Config, r: &Request, t: u64, p: &Path, both: bool) -> (Issuer, Approval) {
    let mut w = c.create(p).unwrap();
    let a = w.issue(r, t).unwrap().approval;
    for (role, id, ack) in [(Role::Spot, "S", "AS"), (Role::Linear, "L", "AL")] {
        let used = w.consume(&a, &a.instruction(role), id, t).unwrap();
        w.record_paper_acceptance(&used, ack, t).unwrap();
        if !both {
            break;
        }
    }
    (w, a)
}
fn spot(t: u64) -> PairFill {
    PairFill {
        order_id: 7,
        match_id: 1,
        qty: 400_000,
        ticks: 9_000_000,
        leaves: 600_000,
        timestamp_ns: t * 1_000_000_000,
        taker: false,
    }
}

#[test]
fn independent_contract_multiplier_partial_fills_and_late_evidence() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let p = &l.primary.0;
    let (mut c, mut r, t, _) = seed::fixture(l.cp.clone());
    let id = &r.package.change.instrument_id;
    let spec = c.opening.universe.linear.get_mut(id).unwrap();
    spec.units.quantity_scale = 3;
    let h = c.opening.snapshot.linear.get_mut(id).unwrap();
    h.position.units = spec.units;
    h.mark.units = spec.units;
    r.package.change.contracts_delta = -10;
    let (mut w, a) = setup(&c, &r, t, p, true);
    let f = spot(t);
    let g = PairFill {
        order_id: 8,
        qty: 3,
        ticks: 9_100_000,
        leaves: 7,
        ..f
    };
    let saved = l.bytes();
    for bad in [
        PairFill { taker: true, ..g },
        PairFill { order_id: 7, ..g },
        PairFill { qty: 11, ..g },
        PairFill {
            ticks: g.ticks - 1,
            ..g
        },
        PairFill {
            timestamp_ns: 0,
            ..g
        },
        PairFill {
            timestamp_ns: u64::MAX,
            ..g
        },
    ] {
        assert!(w.reconcile_fills(&a, &[f], &[bad], t).is_err());
        assert_eq!(saved, l.bytes());
    }
    assert!(w.reconcile_fills(&a, &[f, f], &[g], t).is_err());
    assert_eq!(saved, l.bytes());
    let late = a.expires_at() + 5;
    let x = w.reconcile_fills(&a, &[f], &[g], late).unwrap();
    assert_eq!(
        (x.sequence, x.linear.remaining, x.linear.quote_atoms),
        (7, 7, 273 * USD)
    );
    assert_eq!(x.unmatched_base_atoms, 1_000_000_000_000_000);
    let saved = l.bytes();
    assert!(w.reconcile_fills(&a, &[], &[g], late).is_err());
    assert!(w.reconcile_fills(&a, &[f], &[g], t).is_err());
    assert_eq!(w.snapshot(late).unwrap().balances, a.reservation().after);
    drop(w);
    assert_eq!(c.inspect_exposure(p, 7, &a, late).unwrap(), x);
    assert_eq!(saved, l.bytes());
}

#[test]
fn fill_failure_and_restart() {
    let _guard = SERIAL.lock().unwrap();
    if let Some(root) = env::var_os("FILL_ROOT") {
        let p = Path::new(&root);
        let cp = Checkpoint::new(env::var_os("FILL_KEEP").unwrap(), 73).unwrap();
        let (c, r, t, _) = seed::fixture(cp);
        let (mut w, a) = setup(&c, &r, t, p, false);
        let result = w.reconcile_fills(&a, &[spot(t)], &[], t);
        if env::var_os("FILL_TORN").is_some() {
            assert!(matches!(result, Err(Error::Disk(Io::Io(_)))));
            assert!(matches!(w.exposure(&a, t), Err(Error::Poisoned)));
            return;
        }
        assert_eq!(result.unwrap().sequence, 4);
        fs::write(p.join("ready"), b"ok").unwrap();
        thread::sleep(Duration::from_secs(30));
        panic!("expected SIGKILL");
    }
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, proof) = seed::fixture(l.cp.clone());
    let exe = env::current_exe().unwrap();
    let mut child = Command::new(&exe)
        .args(["--exact", "fill_failure_and_restart"])
        .env("FILL_ROOT", p)
        .env("FILL_KEEP", &l.archive.0)
        .env_remove("FILL_TORN")
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !p.join("ready").exists() && start.elapsed() < Duration::from_secs(10) {
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10))
    }
    let busy = matches!(c.recover(p, 0), Err(Error::Disk(Io::LockBusy)));
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success() && busy && p.join("ready").exists());
    let saved = l.bytes();
    let mut w = c.recover(p, 4).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    assert_eq!(
        w.reconcile_fills(&a, &[spot(t)], &[], t).unwrap().sequence,
        4
    );
    assert!(w.consume(&a, &a.instruction(Role::Linear), "L", t).is_err());
    assert!(w.release_unsent(&a, &proof, t).is_err());
    assert_eq!(w.snapshot(t).unwrap().balances, a.reservation().after);
    assert_eq!(saved, l.bytes());
    drop(w);
    let script =
        r#"trap '' XFSZ && exec prlimit --fsize="$1" -- "$2" --exact fill_failure_and_restart"#;
    for i in 0..3 {
        let other = Lab::new();
        let limit = saved[i].len() - 2;
        let result = Command::new("bash")
            .args(["-c", script, "child"])
            .arg(limit.to_string())
            .arg(&exe)
            .env_remove("BASH_ENV")
            .env("FILL_ROOT", &other.primary.0)
            .env("FILL_KEEP", &other.archive.0)
            .env("FILL_TORN", "yes")
            .output()
            .unwrap();
        assert!(result.status.success(), "{i} {result:?}");
        let bytes = other.bytes();
        assert_eq!(bytes[..i], saved[..i]);
        assert_eq!(bytes[i], &saved[i][..limit]);
        let (cfg, _, _, _) = seed::fixture(other.cp.clone());
        assert!(matches!(
            cfg.recover(&other.primary.0, 0),
            Err(Error::Disk(Io::TruncatedFrame))
        ));
        assert_eq!(bytes, other.bytes());
    }
}

#[test]
fn independently_valid_foreign_checkpoint_is_refused() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let other = Lab::new();
    let mut copies = Vec::new();
    for (lab, discount) in [(&l, 0), (&other, 1)] {
        let (c, r, t, _) = seed::fixture(lab.cp.clone());
        let (mut w, a) = setup(&c, &r, t, &lab.primary.0, false);
        let mut f = spot(t);
        f.ticks -= discount;
        w.reconcile_fills(&a, &[f], &[], t).unwrap();
        drop(w);
        assert_eq!(c.retained_sequence().unwrap(), 4);
        copies.push(lab.bytes());
    }
    let (c, _, _, _) = seed::fixture(l.cp.clone());
    let keep = l.archive.0.join("checkpoints.bin");
    fs::write(&keep, &copies[1][2]).unwrap();
    assert!(matches!(c.recover(&l.primary.0, 4), Err(Error::Diverged)));
    let mut damaged = copies[0][2].clone();
    let n = damaged.len();
    damaged[n - 9] ^= 1;
    fs::write(&keep, damaged).unwrap();
    assert!(c.retained_sequence().is_err());
    assert!(c.recover(&l.primary.0, 4).is_err());
    assert_eq!(l.bytes()[..2], copies[0][..2]);
}

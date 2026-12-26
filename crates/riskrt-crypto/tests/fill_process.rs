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

use riskrt_crypto::Asset::{Btc, Eth};
const SEC: u64 = 1_000_000_000;
const UNIT: u128 = 1_000_000_000_000_000;
fn limits() -> ExposureLimits {
    ExposureLimits {
        asset: Btc,
        max_base_atoms: 4 * UNIT,
        max_usd_cents: 36_000,
        max_duration_ns: 2 * SEC,
        max_mark_age_ns: SEC,
    }
}
fn mark(at_ns: u64) -> SpotMark {
    SpotMark {
        asset: Btc,
        ticks: 9_000_000,
        at_ns,
    }
}
fn short(f: PairFill) -> PairFill {
    PairFill {
        order_id: 8,
        qty: 1,
        ticks: 9_100_000,
        leaves: 0,
        timestamp_ns: f.timestamp_ns + SEC,
        ..f
    }
}
fn rest(f: PairFill) -> PairFill {
    PairFill {
        match_id: 2,
        qty: 600_000,
        leaves: 0,
        timestamp_ns: f.timestamp_ns + 3 * SEC,
        ..f
    }
}

#[test]
fn pinned_limits_repricing_sign_change_timeout_and_flat_recovery() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let p = &l.primary.0;
    let (raw, r, t, proof) = seed::fixture(l.cp.clone());
    for bad in [
        ExposureLimits {
            max_duration_ns: 0,
            ..limits()
        },
        ExposureLimits {
            max_mark_age_ns: 6 * SEC,
            ..limits()
        },
    ] {
        assert!(raw.clone().with_exposure_limits(bad).is_err());
    }
    let c = raw.clone().with_exposure_limits(limits()).unwrap();
    let (mut w, a) = setup(&c, &r, t, p, true);
    let f = spot(t);
    let ns = f.timestamp_ns;
    let g = short(f);
    let m = Some(mark(ns));
    assert!(w.reconcile_fills(&a, &[f], &[], t).is_err());
    assert!(w.monitor(&a, &[], &[], m, ns).is_err());
    let x = w.monitor(&a, &[f], &[], m, ns).unwrap();
    assert!(!x.escalated());
    assert_eq!(
        (x.sequence, x.peak_base_atoms, x.current_cents),
        (7, 4 * UNIT, Some(36_000))
    );
    let saved = l.bytes();
    assert_eq!(w.monitor(&a, &[f], &[], m, ns).unwrap(), x);
    assert!(w.monitor(&a, &[f], &[], None, ns).is_err());
    assert!(w.monitor(&a, &[f], &[g], m, ns + 1).is_err());
    assert_eq!(saved, l.bytes());
    let y = w
        .monitor(
            &a,
            &[f],
            &[],
            Some(SpotMark {
                ticks: 9_000_001,
                ..mark(ns + 1)
            }),
            ns + 1,
        )
        .unwrap();
    assert_eq!(y.current_cents, Some(36_001));
    assert!(y.alerts.usd && !y.alerts.size);
    assert!(w.monitor(&a, &[f], &[], m, ns).is_err());
    let z = w
        .monitor(&a, &[f], &[g], Some(mark(ns + SEC)), ns + SEC)
        .unwrap();
    assert_eq!(
        (z.net_base_atoms, z.since_ns),
        (-6_000_000_000_000_000, Some(ns))
    );
    assert!(z.alerts.size && !z.alerts.duration);
    drop(w);
    assert!(raw.clone().recover(p, 0).is_err());
    assert!(
        raw.with_exposure_limits(ExposureLimits {
            max_usd_cents: 36_001,
            ..limits()
        })
        .unwrap()
        .recover(p, 0)
        .is_err()
    );
    let mut w = c.recover(p, 9).unwrap();
    assert_eq!(w.last_review(t + 1).unwrap(), Some(z));
    let at = ns + 2 * SEC;
    let timeout = w.monitor(&a, &[f], &[g], Some(mark(at)), at).unwrap();
    assert!(timeout.alerts.duration);
    let end = ns + 3 * SEC;
    let flat = w
        .monitor(&a, &[f, rest(f)], &[g], Some(mark(end)), end)
        .unwrap();
    assert_eq!(
        (flat.current_cents, flat.since_ns, flat.longest_ns),
        (Some(0), None, 3 * SEC)
    );
    assert_eq!(
        flat.alerts,
        Alerts {
            size: true,
            usd: true,
            duration: true,
            ..Alerts::default()
        }
    );
    assert!(w.release_unsent(&a, &proof, t + 3).is_err());
    assert_eq!(w.snapshot(t + 3).unwrap().balances, a.reservation().after);
    drop(w);
    assert_eq!(
        c.recover(p, 11).unwrap().last_review(t + 3).unwrap(),
        Some(flat)
    );
}

#[test]
fn flash_exposure_within_one_poll_is_not_erased() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (c, r, t, _) = seed::fixture(l.cp.clone());
    let c = c.with_exposure_limits(limits()).unwrap();
    let (mut w, a) = setup(&c, &r, t, &l.primary.0, true);
    let f = spot(t);
    let n = rest(f).timestamp_ns;
    let x = w
        .monitor(&a, &[f, rest(f)], &[short(f)], Some(mark(n)), n)
        .unwrap();
    assert_eq!(
        (x.net_base_atoms, x.peak_base_atoms, x.peak_cents),
        (0, 6 * UNIT, Some(54_000))
    );
    assert!(x.alerts.duration && x.alerts.size && x.alerts.usd);
    let y = w
        .monitor(&a, &[f, rest(f)], &[short(f)], Some(mark(n)), n + 1)
        .unwrap();
    assert_eq!(
        (y.peak_base_atoms, y.longest_ns, y.alerts),
        (0, 0, x.alerts)
    );
}

#[test]
fn bad_marks_and_late_reports_escalate_without_losing_evidence() {
    let _guard = SERIAL.lock().unwrap();
    for k in 0..6 {
        let l = Lab::new();
        let (c, r, t, _) = seed::fixture(l.cp.clone());
        let c = c.with_exposure_limits(limits()).unwrap();
        let (mut w, a) = setup(&c, &r, t, &l.primary.0, true);
        let f = spot(t);
        let n = f.timestamp_ns + SEC;
        let m = mark(n);
        let bad = [
            None,
            Some(mark(n - SEC)),
            Some(mark(n + 2)),
            Some(SpotMark { asset: Eth, ..m }),
            Some(SpotMark { ticks: 0, ..m }),
            Some(SpotMark { ticks: 1, ..m }),
        ][k];
        let x = w.monitor(&a, &[f], &[], Some(m), n).unwrap();
        assert!(!x.escalated());
        let y = w.monitor(&a, &[f], &[], bad, n + 1).unwrap();
        assert!(y.alerts.market && y.current_cents.is_none() && y.peak_cents.is_none());
        let z = w
            .monitor(&a, &[f], &[short(f)], Some(mark(n + 2)), n + 2)
            .unwrap();
        assert!(z.alerts.uncertain && z.alerts.market);
        assert_eq!(z.current_cents, Some(54_000));
        drop(w);
        assert_eq!(
            c.recover(&l.primary.0, 9)
                .unwrap()
                .last_review(t + 1)
                .unwrap(),
            Some(z)
        );
    }
}

#[test]
fn recovery_between_fill_and_sample_requires_new_observation() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let p = &l.primary.0;
    let (c, r, t, _) = seed::fixture(l.cp.clone());
    let c = c.with_exposure_limits(limits()).unwrap();
    let (mut w, a) = setup(&c, &r, t, p, true);
    let f = spot(t);
    let ns = f.timestamp_ns;
    let m = Some(mark(ns));
    w.monitor(&a, &[f], &[], m, ns).unwrap();
    let one = l.bytes();
    w.monitor(&a, &[f], &[], m, ns + 1).unwrap();
    drop(w);
    let two = l.bytes();
    // Each same-shape sample occupies one fixed-width frame per stream.
    for (i, path) in [
        p.join("commands.bin"),
        p.join("receipts.bin"),
        l.archive.0.join("checkpoints.bin"),
    ]
    .iter()
    .enumerate()
    {
        let frame = two[i].len() - one[i].len();
        fs::write(path, &one[i][..one[i].len() - frame]).unwrap();
    }
    assert!(c.recover(p, 7).is_err());
    let mut w = c.recover(p, 6).unwrap();
    assert!(w.last_review(t).is_err());
    let x = w.monitor(&a, &[f], &[], m, ns + 1).unwrap();
    assert!(x.alerts.uncertain);
    assert_eq!(x.sequence, 7);
    drop(w);
    assert_eq!(c.recover(p, 7).unwrap().last_review(t).unwrap(), Some(x));
    let mut bad = l.bytes()[2].clone();
    bad.pop();
    fs::write(l.archive.0.join("checkpoints.bin"), bad).unwrap();
    assert!(c.recover(p, 0).is_err());
}

#[test]
fn unresolved_second_claim_cannot_be_cleared_by_a_below_limit_mark() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (c, r, t, proof) = seed::fixture(l.cp.clone());
    let c = c.with_exposure_limits(limits()).unwrap();
    let (mut w, a) = setup(&c, &r, t, &l.primary.0, false);
    let leg = a.instruction(Role::Linear);
    let used = w.consume(&a, &leg, "L", t).unwrap();
    let f = spot(t);
    let n = f.timestamp_ns;
    let m = Some(mark(n));
    let x = w.monitor(&a, &[f], &[], m, n).unwrap();
    assert_eq!(
        x.alerts,
        Alerts {
            uncertain: true,
            ..Alerts::default()
        }
    );
    drop(w);
    let mut w = c.recover(&l.primary.0, x.sequence).unwrap();
    assert!(w.consume(&a, &leg, "again", t).is_err());
    assert!(w.release_unsent(&a, &proof, t).is_err());
    w.record_paper_acceptance(&used, "AL", t).unwrap();
    let y = w.monitor(&a, &[f], &[], m, n + 1).unwrap();
    assert_eq!(x.alerts, y.alerts);
    assert_eq!(w.snapshot(t).unwrap().balances, a.reservation().after);
}

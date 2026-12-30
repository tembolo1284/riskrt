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

fn completion_cfg(c: Config) -> Config {
    c.with_exposure_limits(ExposureLimits {
        max_base_atoms: 10 * UNIT,
        max_usd_cents: 90_000,
        ..limits()
    })
    .unwrap()
    .with_hedge_slippage(10)
    .unwrap()
}

fn partial_inputs(cp: Checkpoint) -> (Config, Request, u64) {
    let (mut c, mut r, t, _) = seed::fixture(cp);
    let id = &r.package.change.instrument_id;
    let spec = c.opening.universe.linear.get_mut(id).unwrap();
    spec.units.quantity_scale = 3;
    let h = c.opening.snapshot.linear.get_mut(id).unwrap();
    h.position.units = spec.units;
    h.mark.units = spec.units;
    r.package.change.contracts_delta = -10;
    (c, r, t)
}
fn partial_hedge(l: &Lab) -> (Config, Issuer, Approval, HedgeRequest) {
    let (raw, r, t) = partial_inputs(l.cp.clone());
    let id = &r.package.change.instrument_id;
    let c = completion_cfg(raw);
    let (mut w, a) = setup(&c, &r, t, &l.primary.0, false);
    let n = t * SEC;
    let x = w.monitor(&a, &[spot(t)], &[], Some(mark(n)), n).unwrap();
    let q = HedgeRequest {
        review_sequence: x.sequence,
        role: Role::Linear,
        signed_quantity: -4,
        limit_ticks: 9_100_000,
        expires_ns: n + SEC,
        spot: mark(n),
        linear_id: id.clone(),
        linear_ticks: 9_100_000,
        linear_at_ns: n,
    };
    (c, w, a, q)
}

#[test]
fn hedge_partial_approval_and_single_use_survive_restart() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (c, mut w, a, q) = partial_hedge(&l);
    let n = q.spot.at_ns;
    let t = n / SEC;
    let h = w.approve_hedge(&a, &q, n).unwrap();
    assert_eq!(
        (h.sequence, h.residual_atoms, h.projected_gross_cents),
        (6, 0, 126_400)
    );
    assert!(w.approve_hedge(&a, &q, n).is_err());
    drop(w);
    assert_eq!(c.retained_sequence().unwrap(), 6);
    let mut w = c.recover(&l.primary.0, 6).unwrap();
    assert_eq!(w.hedge_record(t).unwrap().unwrap().approval, h);
    let saved = l.bytes();
    assert!(w.consume_hedge(&h, &q, "S", n + 1).is_err());
    assert!(w.consume_hedge(&h, &q, "paper", q.expires_ns).is_err());
    let mut changed = q.clone();
    changed.limit_ticks += 1;
    assert!(w.consume_hedge(&h, &changed, "paper", n + 1).is_err());
    let mut forged = h.clone();
    forged.residual_atoms = 1;
    assert!(w.consume_hedge(&forged, &q, "paper", n + 1).is_err());
    assert_eq!(l.bytes(), saved);
    let used = w.consume_hedge(&h, &q, "paper", n + 1).unwrap();
    assert_eq!(used.approval_id, (73, 6));
    assert_eq!(used.sequence, 7);
    drop(w);
    let mut w = c.recover(&l.primary.0, 7).unwrap();
    assert_eq!(w.hedge_record(t).unwrap().unwrap().used, Some(used));
    assert!(w.consume_hedge(&h, &q, "retry", n + 2).is_err());
    assert!(
        w.consume(&a, &a.instruction(Role::Linear), "retry", t)
            .is_err()
    );
    assert!(w.release_unsent(&a, "proof", t).is_err());
    assert_eq!(w.snapshot(t).unwrap().balances, a.reservation().after);
    let x = w.monitor(&a, &[spot(t)], &[], Some(q.spot), n + 2).unwrap();
    assert!(x.alerts.uncertain);
    assert_eq!(x.net_base_atoms, 4 * UNIT as i128);
    assert!(
        w.approve_hedge(
            &a,
            &HedgeRequest {
                review_sequence: x.sequence,
                ..q
            },
            n + 3
        )
        .is_err()
    );
    drop(w);
    assert_eq!(c.retained_sequence().unwrap(), 8);
}

#[test]
fn hedge_rejects_crossing_bad_prices_bad_clocks_and_stale_review() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (_, mut w, a, q) = partial_hedge(&l);
    let n = q.spot.at_ns;
    let saved = l.bytes();
    for bad in [
        HedgeRequest {
            signed_quantity: -5,
            ..q.clone()
        },
        HedgeRequest {
            signed_quantity: 0,
            ..q.clone()
        },
        HedgeRequest {
            signed_quantity: 4,
            ..q.clone()
        },
        HedgeRequest {
            signed_quantity: i64::MIN,
            ..q.clone()
        },
        HedgeRequest {
            limit_ticks: q.limit_ticks - 1,
            ..q.clone()
        },
        HedgeRequest {
            limit_ticks: 9_109_101,
            ..q.clone()
        },
        HedgeRequest {
            expires_ns: n,
            ..q.clone()
        },
        HedgeRequest {
            expires_ns: n + SEC + 1,
            ..q.clone()
        },
        HedgeRequest {
            linear_at_ns: n + 1,
            ..q.clone()
        },
        HedgeRequest {
            linear_at_ns: n - 1,
            ..q.clone()
        },
        HedgeRequest {
            linear_ticks: 0,
            ..q.clone()
        },
        HedgeRequest {
            role: Role::Spot,
            ..q.clone()
        },
        HedgeRequest {
            linear_id: riskrt_crypto::LinearInstrumentId::new("other", "BTC-PERP"),
            ..q.clone()
        },
        HedgeRequest {
            spot: SpotMark {
                asset: Eth,
                ..q.spot
            },
            ..q.clone()
        },
    ] {
        assert!(w.approve_hedge(&a, &bad, n).is_err(), "{bad:?}");
        assert_eq!(l.bytes(), saved);
    }
    let edge = HedgeRequest {
        limit_ticks: 9_109_100,
        signed_quantity: -3,
        ..q.clone()
    };
    let h = w.approve_hedge(&a, &edge, n + 1).unwrap();
    assert_eq!(h.residual_atoms, UNIT as i128);
    let t = n / SEC;
    let x = w.monitor(&a, &[spot(t)], &[], Some(q.spot), n + 2).unwrap();
    assert!(w.consume_hedge(&h, &edge, "late", n + 3).is_err());
    let next = HedgeRequest {
        review_sequence: x.sequence,
        ..q
    };
    let h2 = w.approve_hedge(&a, &next, n + 4).unwrap();
    assert_ne!(h.sequence, h2.sequence);
    assert!(w.consume_hedge(&h2, &next, "clock", n + 3).is_err());
}

#[test]
fn hedge_checks_existing_portfolio_before_buying_spot() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (mut c, r, t, _) = seed::fixture(l.cp.clone());
    let o = &mut c.opening;
    o.snapshot.spot.get_mut(&Btc).unwrap().position_lots = 100_000;
    o.basis_limits.max_gross_cents = 210_000;
    o.basis_limits.max_stress_loss_cents = 22_000;
    o.basis_limits.max_abs_net_delta_cents = 110_000;
    o.limits.max_financing_debit_cents = 40;
    o.limits.max_gross_carry_debit_cents = 350;
    let c = completion_cfg(c);
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let u = w.consume(&a, &a.instruction(Role::Linear), "L", t).unwrap();
    w.record_paper_acceptance(&u, "AL", t).unwrap();
    let n = t * SEC;
    let g = PairFill {
        taker: false,
        timestamp_ns: n,
        ..short(spot(t))
    };
    let x = w.monitor(&a, &[], &[g], Some(mark(n)), n).unwrap();
    let mut q = HedgeRequest {
        review_sequence: x.sequence,
        role: Role::Spot,
        signed_quantity: 1_000_000,
        limit_ticks: 9_000_000,
        expires_ns: n + SEC,
        spot: mark(n),
        linear_id: r.package.change.instrument_id.clone(),
        linear_ticks: 9_100_000,
        linear_at_ns: n,
    };
    assert!(matches!(
        w.approve_hedge(&a, &q, n),
        Err(Error::Book(riskrt_crypto::collateral::Error::Limits))
    ));
    q.signed_quantity = 900_000;
    assert_eq!(
        w.approve_hedge(&a, &q, n).unwrap().residual_atoms,
        -(UNIT as i128)
    );
}

#[test]
fn hedge_torn_use_fails_closed_in_all_three_streams() {
    let _guard = SERIAL.lock().unwrap();
    if let Some(root) = env::var_os("HEDGE_ROOT") {
        let (raw, _, t) =
            partial_inputs(Checkpoint::new(env::var_os("HEDGE_KEEP").unwrap(), 73).unwrap());
        let mut w = completion_cfg(raw).recover(root, 6).unwrap();
        let h = w.hedge_record(t).unwrap().unwrap().approval;
        assert!(matches!(
            w.consume_hedge(&h, &h.request, "risk-use", t * SEC),
            Err(Error::Disk(Io::Io(_)))
        ));
        assert!(matches!(w.hedge_record(t), Err(Error::Poisoned)));
        return;
    }
    let l = Lab::new();
    let (_, mut w, a, q) = partial_hedge(&l);
    let h = w.approve_hedge(&a, &q, q.spot.at_ns).unwrap();
    w.consume_hedge(&h, &q, "risk-use", q.spot.at_ns).unwrap();
    drop(w);
    let full = l.bytes();
    for i in 0..3 {
        let other = Lab::new();
        let (c, mut w, a, q) = partial_hedge(&other);
        w.approve_hedge(&a, &q, q.spot.at_ns).unwrap();
        drop(w);
        let cap = full[i].len() - 1;
        let res=Command::new("bash").args(["-c",r#"trap '' XFSZ && exec prlimit --fsize="$1" -- "$2" --exact hedge_torn_use_fails_closed_in_all_three_streams"#,"child"])
            .arg(cap.to_string()).arg(env::current_exe().unwrap()).env_remove("BASH_ENV")
            .env("HEDGE_ROOT",&other.primary.0).env("HEDGE_KEEP",&other.archive.0).output().unwrap();
        assert!(res.status.success(), "{res:?}");
        let damaged = other.bytes();
        assert_eq!(damaged[i], full[i][..cap]);
        assert!(c.recover(&other.primary.0, 0).is_err());
        assert_eq!(damaged, other.bytes());
    }
}

#[test]
fn hedge_checks_working_tail_pinned_policy_and_freeze() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (raw, r, t) = partial_inputs(l.cp.clone());
    assert!(raw.clone().with_hedge_slippage(10).is_err());
    let limited = raw.with_exposure_limits(limits()).unwrap();
    assert!(limited.clone().with_hedge_slippage(101).is_err());
    let c = limited.clone().with_hedge_slippage(10).unwrap();
    let (mut w, a) = setup(&c, &r, t, &l.primary.0, false);
    let n = t * SEC;
    let x = w.monitor(&a, &[spot(t)], &[], Some(mark(n)), n).unwrap();
    assert!(!x.escalated());
    let q = HedgeRequest {
        review_sequence: x.sequence,
        role: Role::Linear,
        signed_quantity: -4,
        limit_ticks: 9_100_000,
        expires_ns: n + SEC,
        spot: mark(n),
        linear_id: r.package.change.instrument_id.clone(),
        linear_ticks: 9_100_000,
        linear_at_ns: n,
    };
    assert!(matches!(
        w.approve_hedge(&a, &q, n),
        Err(Error::Book(riskrt_crypto::collateral::Error::Limits))
    ));
    drop(w);
    assert!(
        limited
            .with_hedge_slippage(11)
            .unwrap()
            .recover(&l.primary.0, 0)
            .is_err()
    );
    let other = Lab::new();
    let (_, mut w, a, q) = partial_hedge(&other);
    let h = w.approve_hedge(&a, &q, n).unwrap();
    w.freeze(&a, t).unwrap();
    assert!(w.consume_hedge(&h, &q, "frozen", n).is_err());
}

fn end_pair(n: u64) -> [LegEnd; 2] {
    [
        LegEnd {
            kind: EndKind::Cancelled,
            use_sequence: 2,
            order_id: 7,
            cancelled: 1_000_000,
            at_ns: n,
            digest: [1; 32],
        },
        LegEnd {
            kind: EndKind::Unused,
            use_sequence: 0,
            order_id: 0,
            cancelled: 0,
            at_ns: 0,
            digest: [2; 32],
        },
    ]
}

#[test]
fn terminal_zero_fill_exact_release_replay_and_no_reuse() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (c, r, t, _) = seed::fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let original = w.snapshot(t).unwrap().balances;
    let a = w.issue(&r, t).unwrap().approval;
    let n = t * SEC;
    let ends = end_pair(n);
    assert!(w.reconcile_terminal(&a, ends, n).is_err());
    let u = w.consume(&a, &a.instruction(Role::Spot), "S", t).unwrap();
    assert!(w.reconcile_terminal(&a, ends, n).is_err());
    w.record_paper_acceptance(&u, "spot", t).unwrap();
    let saved = l.bytes();
    for bad in [
        LegEnd {
            order_id: 0,
            ..ends[0]
        },
        LegEnd {
            cancelled: 999_999,
            ..ends[0]
        },
        LegEnd {
            digest: [0; 32],
            ..ends[0]
        },
        LegEnd {
            use_sequence: 9,
            ..ends[0]
        },
        LegEnd {
            at_ns: n + 1,
            ..ends[0]
        },
        LegEnd {
            at_ns: n - 1,
            ..ends[0]
        },
        ends[1],
    ] {
        assert!(w.reconcile_terminal(&a, [bad, ends[1]], n).is_err());
        assert_eq!(saved, l.bytes());
    }
    let x = w.reconcile_terminal(&a, ends, n).unwrap();
    assert_eq!(x.exposure.sequence, 4);
    assert_eq!(
        x.balances.after,
        riskrt_crypto::collateral::View {
            sequence: 2,
            ..original
        }
    );
    assert_eq!(w.issue(&r, t).unwrap().status, Status::Released);
    assert!(w.consume(&a, &a.instruction(Role::Linear), "L", t).is_err());
    assert!(w.release_unsent(&a, "duplicate", t).is_err());
    let mut raw = riskrt_crypto::collateral::Book::open(c.opening.clone(), 2).unwrap();
    raw.apply(a.reservation().event.clone()).unwrap();
    assert!(raw.apply(x.balances.event.clone()).is_err());
    drop(w);
    let saved = l.bytes();
    assert_eq!(c.retained_sequence().unwrap(), 4);
    assert!(c.recover(&l.primary.0, 5).is_err());
    let mut w = c.recover(&l.primary.0, 4).unwrap();
    assert_eq!(w.reconcile_terminal(&a, ends, n + 1).unwrap(), x);
    let mut wrong = ends;
    wrong[0].digest = [7; 32];
    assert!(w.reconcile_terminal(&a, wrong, n + 2).is_err());
    assert_eq!(saved, l.bytes());
}

#[test]
fn terminal_matched_buy_sell_and_late_fill_residual() {
    let _guard = SERIAL.lock().unwrap();
    for sell in [false, true] {
        for late in [false, true] {
            let l = Lab::new();
            let (mut c, mut r, t) = partial_inputs(l.cp.clone());
            if sell {
                let s = c.opening.snapshot.spot.get_mut(&Btc).unwrap();
                s.position_lots = 1_000_000;
                s.available_lots = 1_000_000;
                let id = &r.package.change.instrument_id;
                c.opening
                    .snapshot
                    .linear
                    .get_mut(id)
                    .unwrap()
                    .position
                    .contracts = -10;
                r.package.change.spot_lots_delta = -1_000_000;
                r.package.change.contracts_delta = 10;
            }
            let (mut w, a) = setup(&c, &r, t, &l.primary.0, true);
            let f = spot(t);
            let mut spot = vec![f];
            if late {
                spot.push(PairFill {
                    qty: 200_000,
                    leaves: 400_000,
                    match_id: 3,
                    timestamp_ns: f.timestamp_ns + 2,
                    ..f
                })
            }
            let g = PairFill {
                qty: 4,
                leaves: 6,
                timestamp_ns: f.timestamp_ns + 1,
                ..short(f)
            };
            let n = (t + 1) * SEC;
            w.reconcile_fills(&a, &spot, &[g], t + 1).unwrap();
            let mut ends = end_pair(n);
            ends[0].cancelled = spot.last().unwrap().leaves;
            ends[1] = LegEnd {
                kind: EndKind::Disconnected,
                use_sequence: 4,
                order_id: 8,
                cancelled: 6,
                at_ns: n,
                digest: [2; 32],
            };
            let mut bad = ends;
            bad[1].order_id = 7;
            assert!(w.reconcile_terminal(&a, bad, n).is_err());
            let x = w.reconcile_terminal(&a, ends, n).unwrap();
            let v = &x.balances.after;
            let h = v.active.as_ref().unwrap();
            let before = &a.reservation().after;
            let initial = before.active.as_ref().unwrap();
            assert!(h.frozen);
            assert_eq!(h.extra_collateral_atoms, initial.extra_collateral_atoms);
            assert_eq!(h.fee_atoms, initial.fee_atoms);
            assert_eq!(v.collateral_free_atoms, before.collateral_free_atoms);
            let price = if late { 540 * USD } else { 360 * USD };
            assert_eq!(
                x.gross_usd_atoms,
                if sell {
                    1200 * USD + price
                } else {
                    1200 * USD - price
                }
            );
            let qty = if late { 600_000 } else { 400_000 };
            assert_eq!(x.position_lots, if sell { 1_000_000 - qty } else { qty });
            assert_eq!(x.contracts, if sell { -6 } else { -4 });
            let net = if late { 2 * UNIT as i128 } else { 0 };
            assert_eq!(
                x.exposure.unmatched_base_atoms,
                if sell { -net } else { net }
            );
            assert_eq!(
                v.cash_free_atoms - before.cash_free_atoms,
                if !late && !sell { 540 * USD } else { 0 }
            );
            assert_eq!(v.free_lots[&Btc], if !late && sell { 600_000 } else { 0 });
            assert_eq!(
                v.cash_free_atoms + h.purchase_atoms,
                before.cash_free_atoms + initial.purchase_atoms
            );
            assert_eq!(v.free_lots[&Btc] + h.sell_lots, initial.sell_lots);
            assert_eq!(
                w.snapshot(t + 1).unwrap().latest.unwrap().status,
                Status::Frozen
            );
            let mut extra = spot.clone();
            extra.push(PairFill {
                qty: ends[0].cancelled,
                match_id: 4,
                leaves: 0,
                timestamp_ns: n,
                ..f
            });
            assert!(w.reconcile_fills(&a, &extra, &[g], t + 1).is_err());
            drop(w);
            let floor = x.exposure.sequence;
            assert_eq!(c.retained_sequence().unwrap(), floor);
            let w = c.recover(&l.primary.0, floor).unwrap();
            assert_eq!(w.terminal_receipt(t + 1).unwrap(), Some(x));
        }
    }
}

#[test]
fn terminal_unused_hedge_invalidated_spent_hedge_retained() {
    let _guard = SERIAL.lock().unwrap();
    for spend in [false, true] {
        let l = Lab::new();
        let (c, mut w, a, q) = partial_hedge(&l);
        let n = q.spot.at_ns;
        let h = w.approve_hedge(&a, &q, n).unwrap();
        let used = spend.then(|| w.consume_hedge(&h, &q, "once", n + 1).unwrap());
        let mut ends = end_pair(n + 2);
        ends[0].cancelled = 600_000;
        let x = w.reconcile_terminal(&a, ends, n + 2).unwrap();
        assert_eq!(x.unresolved_hedge, used);
        assert_eq!(
            x.balances.after.cash_free_atoms,
            a.reservation().after.cash_free_atoms
        );
        assert!(w.consume_hedge(&h, &q, "retry", n + 3).is_err());
        let t = n / SEC;
        let y = w.monitor(&a, &[spot(t)], &[], Some(q.spot), n + 3).unwrap();
        assert_eq!(y.alerts.uncertain, spend);
        assert_eq!(y.net_base_atoms, 4 * UNIT as i128);
        drop(w);
        let mut w = c.recover(&l.primary.0, y.sequence).unwrap();
        assert_eq!(w.reconcile_terminal(&a, ends, n + 4).unwrap(), x);
        assert!(w.consume_hedge(&h, &q, "retry", n + 5).is_err());
    }
}

#[test]
fn terminal_interrupted_release_fails_closed() {
    let _guard = SERIAL.lock().unwrap();
    if let Some(root) = env::var_os("TERM10_ROOT") {
        let (c, r, t, _) =
            seed::fixture(Checkpoint::new(env::var_os("TERM10_KEEP").unwrap(), 73).unwrap());
        let mut w = c.recover(root, 3).unwrap();
        let a = w.issue(&r, t).unwrap().approval;
        assert!(matches!(
            w.reconcile_terminal(&a, end_pair(t * SEC), t * SEC),
            Err(Error::Disk(Io::Io(_)))
        ));
        assert!(matches!(w.snapshot(t), Err(Error::Poisoned)));
        return;
    }
    let l = Lab::new();
    let (c, r, t, _) = seed::fixture(l.cp.clone());
    let (mut w, a) = setup(&c, &r, t, &l.primary.0, false);
    w.reconcile_terminal(&a, end_pair(t * SEC), t * SEC)
        .unwrap();
    drop(w);
    let full = l.bytes();
    for i in 0..3 {
        let x = Lab::new();
        let (c, r, t, _) = seed::fixture(x.cp.clone());
        drop(setup(&c, &r, t, &x.primary.0, false));
        let cap = full[i].len() - 1;
        let res=Command::new("bash").args(["-c",r#"trap '' XFSZ && exec prlimit --fsize="$1" -- "$2" --exact terminal_interrupted_release_fails_closed"#,"child"])
            .arg(cap.to_string()).arg(env::current_exe().unwrap()).env_remove("BASH_ENV")
            .env("TERM10_ROOT",&x.primary.0).env("TERM10_KEEP",&x.archive.0).output().unwrap();
        assert!(res.status.success(), "{res:?}");
        let damaged = x.bytes();
        assert_eq!(damaged[i], full[i][..cap]);
        assert!(c.recover(&x.primary.0, 0).is_err());
        assert_eq!(x.bytes(), damaged);
    }
}

#[test]
fn terminal_monitored_refund_needs_fresh_clean_review() {
    let _guard = SERIAL.lock().unwrap();
    for (age, valid, refund) in [(SEC - 1, true, 540), (SEC, true, 0), (0, false, 0)] {
        let l = Lab::new();
        let (raw, r, t) = partial_inputs(l.cp.clone());
        let c = completion_cfg(raw);
        let (mut w, a) = setup(&c, &r, t, &l.primary.0, true);
        let f = spot(t);
        let g = PairFill {
            qty: 4,
            leaves: 6,
            ..short(f)
        };
        let n = g.timestamp_ns;
        let v = w
            .monitor(&a, &[f], &[g], valid.then_some(mark(n)), n)
            .unwrap();
        assert_eq!(v.escalated(), !valid);
        let mut ends = end_pair(n);
        ends[0].cancelled = 600_000;
        ends[1] = LegEnd {
            kind: EndKind::Disconnected,
            use_sequence: 4,
            order_id: 8,
            cancelled: 6,
            at_ns: n,
            digest: [2; 32],
        };
        let x = w.reconcile_terminal(&a, ends, n + age).unwrap();
        assert_eq!(
            x.balances.after.cash_free_atoms - a.reservation().after.cash_free_atoms,
            refund * USD
        );
        drop(w);
        let w = c.recover(&l.primary.0, x.exposure.sequence).unwrap();
        assert_eq!(w.terminal_receipt(t + 2).unwrap(), Some(x));
    }
}

#[path = "fill_process/hedge_fees.rs"]
mod hedge_fees;

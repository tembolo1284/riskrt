use super::{Bid, Error, FORK, Lab, NS, PaperCoordinator, Policy, USD, fixture, policy, wallet};
use riskrt_crypto::ledger::durable::paper::equity::{
    ladder::Tier::*,
    recovery::{Cover, Log, Outcome::*, Request, Row, Rules, Trial},
};
use std::{fs, path::Path, process::Command};
const M: u64 = 1_798_416_000 * NS;
const D: u64 = 86400 * NS;
const W: u64 = M + 7 * D;
const RULE: Rules = Rules {
    version: 5,
    trial: Some(Trial {
        below_bp: 100,
        dwell_ns: NS,
    }),
};
fn config() -> Policy {
    Policy {
        opening: 100 * USD,
        ..policy()
    }
}
fn start(l: &Lab, r: Rules) -> Log {
    Log::create(&l.0.join("p"), &l.0.join("k"), config(), r).unwrap()
}
fn reopen(root: &Path, r: Rules, v: &[Row]) -> Result<Log, Error> {
    Log::recover(&root.join("p"), &root.join("k"), config(), r, v)
}
fn paths(l: &Lab) -> [std::path::PathBuf; 2] {
    ["p", "k"].map(|s| l.0.join(s).join("recovery.bin"))
}
fn bytes(l: &Lab) -> [Vec<u8>; 2] {
    paths(l).map(|p| fs::read(p).unwrap())
}

fn tape(edge: Option<u64>) -> Vec<Row> {
    build(edge, 0)
}
fn build(edge: Option<u64>, fault: u8) -> Vec<Row> {
    let l = Lab::new();
    let s = fixture::scenario();
    let mut p = PaperCoordinator::create(l.0.join("paper"), s.genesis).unwrap();
    let mut v = Vec::new();
    for n in 1u64..=18 {
        if n == 2 {
            let a = p.admit(s.command.clone()).unwrap();
            p.consume(a.intent, 1001).unwrap();
            p.apply_fill(s.fill.clone()).unwrap();
            p.reconcile_terminal(s.terminal.clone()).unwrap();
        }
        let t = match n {
            1..=3 => M + (n - 1) * NS,
            4 => M + D,
            5..=11 => W + (n - 5) * NS / 2,
            _ => W + 3 * NS + (n - 11) * NS,
        };
        let mut w = wallet(if n == 1 { 0 } else { 4 });
        w.number = n;
        w.observed_ns = t;
        w.cut.market = n;
        if n == 7 && fault == 3 {
            w.observed_ns -= NS / 2
        }
        let sequence = n + u64::from(n >= 7 && fault == 1);
        let until = if n == 6 && fault == 2 {
            t + NS / 2
        } else {
            t + 2 * NS
        };
        let book = if n == 7 && fault == 4 { t - NS / 2 } else { t };
        w.cash -= 9900 * USD;
        let cents = match n {
            2 | 18 => 1_000_000,
            5..=7 if edge.is_some() => edge.unwrap_or_default(),
            _ if edge.is_some() => 5_050_000,
            _ => 5_100_000,
        };
        let sample = p
            .equity_sample(
                w,
                Bid {
                    session: 42,
                    publication: n,
                    sequence,
                    received: t,
                    exchange: t,
                    book,
                    now: t,
                    until,
                    cents,
                    size_e8: 40000,
                },
            )
            .unwrap();
        let cover = (n > 1).then(|| Cover {
            at_ns: t,
            fill: "execution-1".into(),
            reconciled: true,
            pending: 0,
            stop: 40000,
            target: 40000,
            open: USD / 2,
            additional: USD / 4,
        });
        let pair = match n {
            3 | 4 | 6 | 7 => Some((Critical, Halted)),
            9..=11 => Some((Halted, Restricted)),
            13 => Some((Restricted, Defensive)),
            15 => Some((Defensive, Caution)),
            17 => Some((Caution, Normal)),
            _ => None,
        };
        let request = pair.map(|(from, to)| Request {
            id: if n == 9 { 7 } else { n.into() },
            evidence: if n == 10 { 107 } else { 100 + u128::from(n) },
            history: 1201,
            version: 5,
            number: n,
            at_ns: t,
            from,
            to,
            reason: if from == Critical { 2 } else { 1 },
        });
        v.push(Row {
            sample,
            cover,
            request,
        });
    }
    v
}

#[test]
fn path() {
    let _lock = FORK.read().unwrap();
    let v = tape(None);
    let l = Lab::new();
    let mut a = start(&l, RULE);
    assert!(a.last().unwrap().is_none());
    drop(a);
    a = reopen(&l.0, RULE, &[]).unwrap();
    let want = [
        Normal, Critical, Critical, Critical, Critical, Critical, Halted, Halted, Halted, Halted,
        Restricted, Restricted, Defensive, Defensive, Caution, Caution, Normal, Critical,
    ];
    for (i, x) in v.iter().enumerate() {
        let s = a.record(x).unwrap().unwrap();
        assert_eq!(s.effective, want[i]);
        assert_eq!(
            s.outcome,
            match i + 1 {
                3 | 4 => Blocked,
                6 => Waiting,
                7 | 11 | 13 | 15 | 17 => Applied,
                9 | 10 => Reused,
                _ => Observed,
            }
        );
        let m = s.report.ladder;
        if i >= 1 {
            assert_eq!(m.tier, Critical)
        }
        if i >= 2 {
            assert_eq!(s.report.high(), 1001796 * (USD / 10000))
        }
        if i == 2 {
            assert!(m.day.halted && m.week.halted)
        }
        if i == 3 {
            assert!(!m.day.halted && m.week.halted)
        }
        if i == 4 {
            assert_eq!(s.since, Some(W))
        }
        if i == 16 {
            assert_eq!(m.high, m.equity)
        }
        let before = bytes(&l);
        drop(a);
        a = reopen(&l.0, RULE, &v[..=i]).unwrap();
        assert_eq!(a.last().unwrap(), Some(s));
        assert!(a.record(x).unwrap().is_none());
        assert_eq!(before, bytes(&l));
    }
    let other = Lab::new();
    let mut b = start(&other, RULE);
    for x in &v {
        b.record(x).unwrap();
    }
    assert_eq!(bytes(&l), bytes(&other));
    println!("PASS recovery 18 cuts 5 steps high=100179600000000000000 identical journals");
}

#[test]
fn policy_and_clock() {
    let _lock = FORK.read().unwrap();
    for (bp, ns) in [(0, NS), (301, NS), (100, 0)] {
        let l = Lab::new();
        assert!(
            Log::create(
                &l.0.join("p"),
                &l.0.join("k"),
                config(),
                Rules {
                    trial: Some(Trial {
                        below_bp: bp,
                        dwell_ns: ns
                    }),
                    ..RULE
                }
            )
            .is_err()
        );
        assert!(!l.0.join("p").exists())
    }
    for (rule, want) in [
        (
            Rules {
                trial: None,
                ..RULE
            },
            Disabled,
        ),
        (
            Rules {
                trial: Some(Trial {
                    below_bp: 100,
                    dwell_ns: NS + 1,
                }),
                ..RULE
            },
            Waiting,
        ),
    ] {
        let l = Lab::new();
        let mut a = start(&l, rule);
        for x in &tape(None)[..7] {
            a.record(x).unwrap();
        }
        let s = a.last().unwrap().unwrap();
        assert_eq!((s.effective, s.outcome), (Critical, want));
    }
    for (price, want) in [(4799999, Blocked), (4800000, Blocked), (4800001, Applied)] {
        let l = Lab::new();
        let p = Policy {
            exit_bps: 0,
            ..config()
        };
        let mut a = Log::create(&l.0.join("p"), &l.0.join("k"), p, RULE).unwrap();
        for x in &tape(Some(price))[..7] {
            a.record(x).unwrap();
        }
        assert_eq!(a.last().unwrap().unwrap().outcome, want);
    }
    println!("PASS recovery disabled exact threshold and one ns short refused");
}

#[test]
fn continuity() {
    let _lock = FORK.read().unwrap();
    for fault in 1..=4 {
        let l = Lab::new();
        let mut a = start(&l, RULE);
        for x in &build(None, fault)[..7] {
            a.record(x).unwrap();
        }
        let s = a.last().unwrap().unwrap();
        assert_eq!(
            (s.effective, s.outcome, s.since),
            (Critical, Waiting, Some(W + NS))
        );
    }
    println!("PASS recovery gaps expiry and repeated clocks restart waiting");
}

#[test]
fn limits() {
    let _lock = FORK.read().unwrap();
    for i in 0..11 {
        let mut v = tape(None);
        let c = v[6].cover.as_mut().unwrap();
        match i {
            0 => c.at_ns -= 1,
            1 => c.reconciled = false,
            2 => c.fill.push('x'),
            3 => c.pending = 1,
            4 => c.stop -= 1,
            5 => c.target += 1,
            6 => c.open = 2 * USD,
            7 => c.additional = 4 * USD,
            8 => c.open = 0,
            9 => v[6].cover = None,
            _ => v[5].cover = None,
        }
        let l = Lab::new();
        let mut a = start(&l, RULE);
        for x in &v[..7] {
            a.record(x).unwrap();
        }
        let s = a.last().unwrap().unwrap();
        assert_eq!(s.effective, Critical);
        assert_eq!(s.outcome, if i == 10 { Waiting } else { Blocked });
    }
    println!("PASS recovery 11 coverage and risk holds");
}

#[test]
fn binding() {
    let _lock = FORK.read().unwrap();
    let v = tape(None);
    for i in 0..11 {
        let l = Lab::new();
        let mut a = start(&l, RULE);
        for x in &v[..6] {
            a.record(x).unwrap();
        }
        let mut changed = v[6].clone();
        let d = changed.request.as_mut().unwrap();
        match i {
            0 => d.id = 0,
            1 => d.evidence = 0,
            2 => d.history += 1,
            3 => d.version += 1,
            4 => d.number += 1,
            5 => d.at_ns -= 1,
            6 => d.from = Halted,
            7 => d.to = Restricted,
            8 => d.reason = 1,
            9 => d.id = 6,
            _ => d.evidence = 106,
        }
        let s = a.record(&changed).unwrap().unwrap();
        assert_eq!(s.outcome, if i < 9 { Binding } else { Reused });
        assert_eq!(s.effective, Critical);
        assert!(a.record(&v[6]).is_err());
        assert_eq!(a.last().unwrap(), Some(s));
    }
    println!("PASS recovery 11 decision and evidence mismatches refused");
}

#[test]
fn damage() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let mut a = start(&l, RULE);
    let v = tape(None);
    for x in &v[..6] {
        a.record(x).unwrap();
    }
    let old = bytes(&l);
    a.record(&v[6]).unwrap();
    let good = bytes(&l);
    drop(a);
    let rows = &v[..7];
    assert!(reopen(&l.0, Rules { version: 6, ..RULE }, rows).is_err());
    assert!(
        reopen(
            &l.0,
            Rules {
                trial: None,
                ..RULE
            },
            rows
        )
        .is_err()
    );
    assert!(reopen(&l.0, RULE, &v[..6]).is_err());
    let mut bad = rows.to_vec();
    bad[6].request.as_mut().unwrap().evidence += 1;
    assert!(reopen(&l.0, RULE, &bad).is_err());
    for (i, p) in paths(&l).iter().enumerate() {
        let mut corrupt = good[i].clone();
        let j = corrupt.len() - 10;
        corrupt[j] ^= 1;
        for b in [&corrupt[..], &old[i], &good[i][..j]] {
            fs::write(p, b).unwrap();
            assert!(reopen(&l.0, RULE, rows).is_err());
            assert_eq!(fs::read(p).unwrap(), b);
        }
        fs::write(p, &good[i]).unwrap();
    }
    assert!(reopen(&l.0, RULE, rows).is_ok());
    for (p, b) in paths(&l).iter().zip(&old) {
        fs::write(p, b).unwrap()
    }
    assert!(reopen(&l.0, RULE, rows).is_err());
    println!("PASS recovery wrong rules divergent torn and dual rollback refused");
}

#[test]
fn restart() {
    let _lock = FORK.write().unwrap();
    let v = tape(None);
    if std::env::var_os("RISKRT_RECOVERY_CHILD").is_some() {
        let mut a = reopen(Path::new("."), RULE, &v[..6]).unwrap();
        assert_eq!(a.record(&v[6]).unwrap().unwrap().outcome, Applied);
        return;
    }
    let l = Lab::new();
    let mut a = start(&l, RULE);
    for r in &v[..6] {
        a.record(r).unwrap();
    }
    drop(a);
    let child = Command::new(std::env::current_exe().unwrap())
        .current_dir(&l.0)
        .env("RISKRT_RECOVERY_CHILD", "1")
        .args(["--exact", "recovery_cases::restart"])
        .output()
        .unwrap();
    assert!(
        child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "{child:?}"
    );
    let mut a = reopen(&l.0, RULE, &v[..7]).unwrap();
    assert_eq!(a.last().unwrap().unwrap().effective, Halted);
    a.record(&v[7]).unwrap();
    assert_eq!(a.record(&v[8]).unwrap().unwrap().outcome, Reused);
    println!("PASS recovery fresh process retained timer and consumed ID");
}

#[cfg(target_os = "linux")]
#[test]
fn torn() {
    let _lock = FORK.write().unwrap();
    if std::env::var_os("RISKRT_RECOVERY_LIMIT").is_none() {
        let child = Command::new("bash")
            .args([
                "-c",
                r#"trap '' XFSZ && exec prlimit --fsize=4096 -- "$1" --exact recovery_cases::torn"#,
                "child",
            ])
            .arg(std::env::current_exe().unwrap())
            .env_remove("BASH_ENV")
            .env("RISKRT_RECOVERY_LIMIT", "1")
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        println!("PASS recovery interrupted append poisoned and restart refused");
        return;
    }
    let l = Lab::new();
    let mut a = start(&l, RULE);
    let v = tape(None);
    for (i, r) in v.iter().enumerate() {
        match a.record(r) {
            Ok(Some(_)) => continue,
            Err(Error::Storage(_)) => {
                assert!(matches!(a.last(), Err(Error::Poisoned)));
                assert!(matches!(a.record(r), Err(Error::Poisoned)));
                assert_eq!(bytes(&l)[0].len(), 4096);
                drop(a);
                assert!(reopen(&l.0, RULE, &v[..i]).is_err());
                return;
            }
            other => panic!("{other:?}"),
        }
    }
    panic!("limit did not interrupt write")
}

use super::*;
use decisions::{Error, Log, Update::*};
use std::{path::Path, process::Command};

macro_rules! view {
    ($d:ident) => {
        $d.m.bracket_observation(
            &$d.p,
            $d.w.clone(),
            $d.t,
            Checks {
                portfolio: &$d.e,
                slip_cents: $d.slip,
            },
        )
    };
}
fn pair(l: &Lab) -> [Vec<u8>; 2] {
    l.paths()
        .map(|p| fs::read(p.with_file_name("decisions.bin")).unwrap())
}

#[test]
fn exact() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let before = bytes(&l);
    let o = view!(d).unwrap();
    let mut log = Log::create(&b, &d.p, &o).unwrap();
    let rows = [plan(10, 50000), plan(20, 45455), plan(30, 45454)];
    for (i, x) in rows.iter().enumerate() {
        let Recorded(n, r) = log.record(&view!(d).unwrap(), x).unwrap() else {
            panic!()
        };
        assert_eq!(n, i as u64 + 1);
        assert_eq!(r.fits(), i == 2);
        assert_eq!(r.max_lots, Some(45454));
        assert_eq!(r.plan, *x);
        if i == 2 {
            assert_eq!(r.stop_loss, 1504442012000000000)
        }
    }
    let saved = pair(&l);
    drop(log);
    let mut log = Log::recover(&b, &d.p, &o, &rows).unwrap();
    for (i, x) in rows.iter().enumerate() {
        assert!(matches!(log.record(&view!(d).unwrap(),x),Ok(Retry(n)) if n==i as u64+1))
    }
    assert_eq!(log.status().unwrap(), (3, false));
    assert_eq!(saved, pair(&l));
    assert_eq!(before, bytes(&l));
    assert_eq!(d.p.status().unwrap().approval_count, 0);
    println!("PASS decisions two denials one fit max=45454 retries unchanged zero approvals")
}

#[test]
fn collisions() {
    let _lock = FORK.read().unwrap();
    for k in 0..5 {
        let l = Lab::new();
        let (mut d, _, mut h) = setup(&l);
        let b = Book::create(&mut h, L).unwrap();
        let o = view!(d).unwrap();
        let mut log = Log::create(&b, &d.p, &o).unwrap();
        let x = plan(10, 50000);
        log.record(&o, &x).unwrap();
        let mut y = plan(20, 1);
        match k {
            0 => y = plan(10, 1),
            1 => y.id = x.stop.id,
            2 => {
                y.entry = x.target.id;
                y.stop.parent = y.entry;
                y.target.parent = y.entry
            }
            3 => {
                y.stop.id = x.id;
                y.target.sibling = y.stop.id
            }
            _ => {
                y.target.id = x.entry;
                y.stop.sibling = y.target.id
            }
        }
        assert!(matches!(log.record(&o, &y), Ok(Conflict(2))));
        drop(log);
        let mut log = Log::recover(&b, &d.p, &o, &[x.clone(), y]).unwrap();
        assert_eq!(log.status().unwrap(), (2, true));
        let saved = pair(&l);
        for v in [x, plan(40, 5)] {
            assert!(matches!(log.record(&o, &v), Err(Error::Frozen)))
        }
        assert_eq!(pair(&l), saved)
    }
    println!("PASS decisions five ID conflicts froze across reopen")
}

#[test]
fn holds() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let x = plan(10, 100);
    let mut log = Log::create(&b, &d.p, &view!(d).unwrap()).unwrap();
    let mut y = x.clone();
    y.target.reduce_only = false;
    assert!(matches!(
        log.record(&view!(d).unwrap(), &y),
        Err(Error::Review(Hold::Links))
    ));
    assert!(matches!(
        log.record(&view!(d).unwrap(), &x),
        Ok(Recorded(1, _))
    ));
    let saved = pair(&l);
    d.e.cash -= 1;
    assert!(matches!(
        log.record(&view!(d).unwrap(), &x),
        Err(Error::Review(_))
    ));
    d.e.cash += 1;
    d.slip += 1;
    assert!(matches!(
        log.record(&view!(d).unwrap(), &x),
        Err(Error::Binding)
    ));
    d.slip -= 1;
    d.t.mono += NS;
    assert!(matches!(view!(d), Err(Hold::Market)));
    assert_eq!(saved, pair(&l));
    println!("PASS decisions malformed links changed wallet stress and expired quote held")
}

#[test]
fn archive() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let mut o = view!(d).unwrap();
    let mut log = Log::create(&b, &d.p, &o).unwrap();
    let x = plan(10, 1);
    let y = plan(20, 1);
    for v in [&x, &y] {
        log.record(&o, v).unwrap();
    }
    drop(log);
    let saved = pair(&l);
    let mut z = y.clone();
    z.expires_ns -= 1;
    for a in [
        vec![],
        vec![x.clone()],
        vec![x.clone(), x.clone()],
        vec![y.clone(), x.clone()],
        vec![x.clone(), z],
        vec![x.clone(), y.clone(), plan(30, 1)],
    ] {
        assert!(Log::recover(&b, &d.p, &o, &a).is_err())
    }
    let a = [x, y];
    o.mono += 1;
    assert!(Log::recover(&b, &d.p, &o, &a).is_err());
    o.mono -= 1;
    let other = Lab::new();
    let p = Desk::new(&other, DEPTH, MON, |p| p.max_age_seconds += 1);
    assert!(Log::recover(&b, &p.p, &o, &a).is_err());
    assert!(Log::recover(&b, &d.p, &o, &a).is_ok());
    assert_eq!(pair(&l), saved);
    println!("PASS decisions altered archive clock and same-version policy refused")
}

#[test]
fn occupied() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let mut b = Book::create(&mut h, L).unwrap();
    let a = d.read(&b, &plan(10, 1000)).unwrap();
    b.record(Action {
        order: 11,
        sequence: 1,
        event: Event::Reserve(a.risk.proposal),
    })
    .unwrap();
    b.record(Action {
        order: 11,
        sequence: 2,
        event: Event::Fill {
            leg: Leg::Entry,
            execution: 1,
            cash: 2,
            lots: 400,
        },
    })
    .unwrap();
    let o = view!(d).unwrap();
    let mut log = Log::create(&b, &d.p, &o).unwrap();
    let x = plan(20, 10);
    let Recorded(_, r) = log.record(&o, &x).unwrap() else {
        panic!()
    };
    assert!(!r.fits() && r.max_lots.is_none() && r.risk.reasons.contains(&Reason::ProtectionGap));
    drop(log);
    assert!(Log::recover(&b, &d.p, &o, std::slice::from_ref(&x)).is_ok());
    b.record(Action {
        order: 11,
        sequence: 3,
        event: Event::CancelRequested,
    })
    .unwrap();
    assert!(Log::recover(&b, &d.p, &o, &[x]).is_err());
    println!("PASS decisions protection gap persisted changed capacity refused")
}

#[test]
fn damage() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let o = view!(d).unwrap();
    let mut log = Log::create(&b, &d.p, &o).unwrap();
    let a = [plan(10, 1), plan(20, 2)];
    log.record(&o, &a[0]).unwrap();
    let old = pair(&l);
    log.record(&o, &a[1]).unwrap();
    drop(log);
    let good = pair(&l);
    let paths = l.paths().map(|p| p.with_file_name("decisions.bin"));
    for (i, p) in paths.iter().enumerate() {
        let mut v = good[i].clone();
        let n = v.len();
        v[n - 5] ^= 1;
        for bad in [&v[..], &good[i][..n - 1], &old[i], &good[1 - i]] {
            fs::write(p, bad).unwrap();
            assert!(Log::recover(&b, &d.p, &o, &a).is_err());
            assert_eq!(fs::read(p).unwrap(), bad);
        }
        fs::write(p, &good[i]).unwrap()
    }
    assert!(Log::recover(&b, &d.p, &o, &a).is_ok());
    for (p, v) in paths.iter().zip(old) {
        fs::write(p, v).unwrap()
    }
    assert!(Log::recover(&b, &d.p, &o, &a).is_err());
    println!("PASS decisions damaged torn swapped and dual rollback refused")
}

#[test]
fn restart() {
    let _lock = FORK.write().unwrap();
    let l = Lab::new();
    let (mut d, s, mut h) = setup(&l);
    let x = plan(10, 10);
    let y = plan(20, 20);
    if std::env::var_os("RISKRT_DECISION_CHILD").is_some() {
        d.p = PaperCoordinator::recover("paper", &policy().scope).unwrap();
        let mut h = History::recover(Path::new("a"), Path::new("b"), policy(), &[s]).unwrap();
        let b = Book::recover(&mut h, L, &[]).unwrap();
        let o = view!(d).unwrap();
        let mut log = Log::recover(&b, &d.p, &o, std::slice::from_ref(&x)).unwrap();
        assert!(matches!(log.record(&o, &x), Ok(Retry(1))));
        assert!(matches!(log.record(&o, &y), Ok(Recorded(2, _))));
        return;
    }
    let b = Book::create(&mut h, L).unwrap();
    let o = view!(d).unwrap();
    Log::create(&b, &d.p, &o).unwrap().record(&o, &x).unwrap();
    drop(b);
    drop(h);
    drop(d.p);
    let child = Command::new(std::env::current_exe().unwrap())
        .current_dir(&l.0)
        .env("RISKRT_DECISION_CHILD", "1")
        .args(["--exact", "bracket_cases::decisions_cases::restart"])
        .output()
        .unwrap();
    assert!(
        child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "{child:?}"
    );
    d.p = PaperCoordinator::recover(l.0.join("paper"), &policy().scope).unwrap();
    let mut h = l.open(policy(), Some(&[s])).unwrap();
    let b = Book::recover(&mut h, L, &[]).unwrap();
    assert_eq!(
        Log::recover(&b, &d.p, &o, &[x, y])
            .unwrap()
            .status()
            .unwrap(),
        (2, false)
    );
    println!("PASS decisions fresh process retried first and appended second")
}

#[cfg(target_os = "linux")]
#[test]
fn torn() {
    let _lock = FORK.write().unwrap();
    if std::env::var_os("RISKRT_DECISION_LIMIT").is_none() {
        let child=Command::new("bash").args(["-c",r#"trap '' XFSZ && exec prlimit --fsize=4096 -- "$1" --exact bracket_cases::decisions_cases::torn"#,"child"]).arg(std::env::current_exe().unwrap()).env_remove("BASH_ENV").env("RISKRT_DECISION_LIMIT","1").output().unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        println!("PASS decisions interrupted append poisoned handle and refused restart");
        return;
    }
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let o = view!(d).unwrap();
    let mut log = Log::create(&b, &d.p, &o).unwrap();
    let mut a = vec![];
    for i in 1..=40 {
        let x = plan(i * 10, 1);
        match log.record(&o, &x) {
            Ok(Recorded(..)) => a.push(x),
            Err(Error::Storage(_)) => {
                assert!(matches!(log.status(), Err(Error::Poisoned)));
                assert!(matches!(log.record(&o, &x), Err(Error::Poisoned)));
                assert_eq!(pair(&l)[0].len(), 4096);
                drop(log);
                assert!(Log::recover(&b, &d.p, &o, &a).is_err());
                return;
            }
            other => panic!("{other:?}"),
        }
    }
    panic!("write did not fail")
}

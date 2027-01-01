use super::{FORK, History, Lab, USD, policy, samples};
use riskrt_crypto::ledger::durable::paper::equity::{
    capacity::{
        Book, Change,
        Event::{self, *},
        Fault, Leg, Limits, Row,
    },
    sizing::{Long, Scale},
};
use std::{fs, process::Command};

const L: Limits = Limits {
    bps: 100,
    scale: Scale::Full,
};
fn row(sequence: u64, event: Event) -> Row {
    Row {
        sequence,
        order: 77,
        event,
    }
}
fn entry(n: u64) -> Row {
    row(
        1,
        Reserve(Long {
            lots: n,
            entry_cents: 10_000_000,
            stop_cents: 9_800_000,
            slip_cents: 20_000,
            target_cents: 11_000_000,
            fees_bps: Some([20, 0]),
        }),
    )
}
fn fill(n: u64, leg: Leg, lots: u64) -> Row {
    row(
        n,
        Fill {
            leg,
            execution: u128::from(n),
            cash: u128::from(n) + 100,
            lots,
        },
    )
}
fn tape() -> [Row; 9] {
    [
        entry(1_000_000),
        fill(2, Leg::Entry, 400_000),
        row(3, CancelRequested),
        fill(4, Leg::Entry, 100_000),
        row(5, Cancelled { remaining: 500_000 }),
        row(
            6,
            Protection {
                after_fill: 4,
                stop: 500_000,
                target: 500_000,
            },
        ),
        fill(7, Leg::Target, 200_000),
        row(
            8,
            Protection {
                after_fill: 7,
                stop: 300_000,
                target: 300_000,
            },
        ),
        fill(9, Leg::Stop, 300_000),
    ]
}
fn flat(l: &Lab) -> History {
    let mut h = l.open(policy(), None).unwrap();
    h.record(&samples(40000)[0]).unwrap();
    h
}
fn files(l: &Lab) -> [Vec<u8>; 2] {
    l.paths()
        .map(|p| fs::read(p.with_file_name("capacity.bin")).unwrap())
}

#[test]
fn lifecycle() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let mut h = flat(&l);
    let before = l.bytes();
    let mut b = Book::create(&mut h, L).unwrap();
    let rows = tape();
    let expected = [
        (10u64, 0u64),
        (6, 4),
        (6, 4),
        (5, 5),
        (0, 5),
        (0, 5),
        (0, 3),
        (0, 3),
        (0, 0),
    ];
    for (i, &r) in rows.iter().enumerate() {
        assert_eq!(b.record(r).unwrap(), Change::Recorded);
        let s = b.state().unwrap();
        let (p, o) = expected[i];
        assert_eq!(s.lots(), (p * 100_000, o * 100_000));
        let unit = 24 * USD / 10;
        assert_eq!(
            s.charges(),
            (
                u128::from(p) * unit,
                u128::from(o) * unit,
                u128::from(p) * 1002 * USD / 10
            )
        );
        assert_eq!(s.cancelling, matches!(i, 2..=3));
        assert_eq!(s.gap(), matches!(i, 1..=4 | 6));
        let saved = files(&l);
        drop(b);
        b = Book::recover(&mut h, L, &rows[..=i]).unwrap();
        assert_eq!(b.state().unwrap(), s);
        assert_eq!(b.record(rows[0]).unwrap(), Change::Retry);
        assert_eq!(b.record(r).unwrap(), Change::Retry);
        assert_eq!(files(&l), saved);
    }
    assert_eq!(before, l.bytes());
    println!("PASS capacity USD18 risk=24 cancel=12 partial=7.2 flat=0 nine recoveries");
}

#[test]
fn competition() {
    let _lock = FORK.read().unwrap();
    for (bps, aggregate) in [(100, false), (10, true)] {
        let l = Lab::new();
        let mut h = flat(&l);
        let mut b = Book::create(&mut h, Limits { bps, ..L }).unwrap();
        if aggregate {
            assert!(matches!(
                b.record(entry(416667)),
                Err(Fault::Limit {
                    max_lots: 416666,
                    aggregate: true,
                    ..
                })
            ));
        }
        b.record(entry(250000)).unwrap();
        b.record(fill(2, Leg::Entry, 100000)).unwrap();
        let saved = files(&l);
        let other = Row {
            sequence: 3,
            order: 78,
            ..entry(250000)
        };
        assert!(
            matches!(b.record(other),Err(Fault::Limit{max_lots:0,occupied:true,aggregate:a,..}) if a==aggregate)
        );
        assert_eq!(saved, files(&l));
        assert_eq!(b.state().unwrap().lots(), (150000, 100000));
    }
    println!("PASS capacity competing entries and aggregate boundary");
}

#[test]
fn frozen() {
    let _lock = FORK.read().unwrap();
    let rows = tape();
    for (n, bad) in [
        (1, entry(999999)),
        (2, row(4, CancelRequested)),
        (
            2,
            row(
                3,
                Fill {
                    leg: Leg::Entry,
                    execution: 2,
                    cash: 103,
                    lots: 1,
                },
            ),
        ),
        (
            2,
            row(
                3,
                Fill {
                    leg: Leg::Entry,
                    execution: 3,
                    cash: 102,
                    lots: 1,
                },
            ),
        ),
        (3, row(4, Cancelled { remaining: 1 })),
        (4, fill(5, Leg::Entry, 500001)),
        (
            5,
            row(
                6,
                Protection {
                    after_fill: 4,
                    stop: 500000,
                    target: 0,
                },
            ),
        ),
        (6, fill(7, Leg::Stop, 500001)),
        (7, fill(8, Leg::Stop, 1)),
        (
            7,
            row(
                8,
                Protection {
                    after_fill: 4,
                    stop: 300000,
                    target: 300000,
                },
            ),
        ),
        (
            7,
            Row {
                order: 99,
                ..rows[7]
            },
        ),
    ] {
        let l = Lab::new();
        let mut h = flat(&l);
        let mut b = Book::create(&mut h, L).unwrap();
        let mut log = rows[..n].to_vec();
        for &r in &log {
            b.record(r).unwrap();
        }
        let before = b.state().unwrap();
        assert_eq!(b.record(bad).unwrap(), Change::Review);
        let after = b.state().unwrap();
        assert!(after.frozen);
        assert_eq!(after.charges(), before.charges());
        log.push(bad);
        drop(b);
        let mut b = Book::recover(&mut h, L, &log).unwrap();
        assert_eq!(b.state().unwrap(), after);
        assert!(matches!(b.record(rows[8]), Err(Fault::Frozen)));
    }
    println!("PASS capacity eleven conflicts frozen across recovery");
}

#[test]
fn damage() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let mut h = flat(&l);
    let mut b = Book::create(&mut h, L).unwrap();
    let rows = tape();
    b.record(rows[0]).unwrap();
    let old = files(&l);
    b.record(rows[1]).unwrap();
    let good = files(&l);
    drop(b);
    let log = &rows[..2];
    assert!(Book::recover(&mut h, Limits { bps: 99, ..L }, log).is_err());
    assert!(Book::recover(&mut h, L, &log[..1]).is_err());
    assert!(Book::recover(&mut h, L, &[entry(999999), rows[1]]).is_err());
    let paths = l.paths().map(|p| p.with_file_name("capacity.bin"));
    for i in 0..2 {
        fs::write(&paths[i], &good[i][..good[i].len() - 1]).unwrap();
        assert!(Book::recover(&mut h, L, log).is_err());
        fs::write(&paths[i], &good[i]).unwrap();
    }
    for (p, v) in paths.iter().zip(&old) {
        fs::write(p, v).unwrap()
    }
    assert!(Book::recover(&mut h, L, log).is_err());
    assert_eq!(files(&l), old);
    println!("PASS capacity wrong policy torn copies and rollback refused");
}

#[cfg(target_os = "linux")]
#[test]
fn interrupted() {
    let _lock = FORK.write().unwrap();
    if std::env::var_os("RISKRT_CAP_LIMIT").is_none() {
        let child=Command::new("bash")
.args(["-c",r#"trap '' XFSZ && exec prlimit --fsize=32768 -- "$1" --exact risk_cases::interrupted"#,"child"])
.arg(std::env::current_exe().unwrap()).env_remove("BASH_ENV").env("RISKRT_CAP_LIMIT","1").output().unwrap();
        assert!(child.status.success(), "{child:?}");
        assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        println!("PASS capacity interrupted append poisoned and refused");
        return;
    }
    let l = Lab::new();
    let mut h = flat(&l);
    let mut b = Book::create(&mut h, L).unwrap();
    let mut log = vec![entry(1_000_000)];
    b.record(log[0]).unwrap();
    for n in 2..=512 {
        let r = fill(n, Leg::Entry, 1);
        log.push(r);
        match b.record(r) {
            Ok(Change::Recorded) => continue,
            Err(Fault::Storage(_)) => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(matches!(b.state(), Err(Fault::Poisoned)));
    assert!(matches!(b.record(log[0]), Err(Fault::Poisoned)));
    drop(b);
    assert!(Book::recover(&mut h, L, &log).is_err());
}
#[test]
fn restart() {
    let _lock = FORK.write().unwrap();
    let rows = tape();
    if std::env::var_os("RISKRT_CAP_CHILD").is_some() {
        let mut h =
            History::recover("a".as_ref(), "b".as_ref(), policy(), &samples(40000)[..1]).unwrap();
        let mut b = Book::recover(&mut h, L, &rows[..3]).unwrap();
        assert!(b.state().unwrap().cancelling);
        assert_eq!(b.record(rows[3]).unwrap(), Change::Recorded);
        return;
    }
    let l = Lab::new();
    {
        let mut h = flat(&l);
        let mut b = Book::create(&mut h, L).unwrap();
        for &r in &rows[..3] {
            b.record(r).unwrap();
        }
    }
    assert!(
        Command::new(std::env::current_exe().unwrap())
            .current_dir(&l.0)
            .env("RISKRT_CAP_CHILD", "1")
            .args(["--exact", "risk_cases::restart"])
            .status()
            .unwrap()
            .success()
    );
    let mut h = l.open(policy(), Some(&samples(40000)[..1])).unwrap();
    let b = Book::recover(&mut h, L, &rows[..4]).unwrap();
    assert_eq!(
        b.state().unwrap().charges(),
        (12 * USD, 12 * USD, 501 * USD)
    );
    println!("PASS capacity fresh process retained cancellation and racing fill");
}

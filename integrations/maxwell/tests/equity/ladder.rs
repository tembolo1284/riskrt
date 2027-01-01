use super::{Bid, FORK, Lab, NS, OPEN, PaperCoordinator, USD, fixture, policy, samples, wallet};
use riskrt_crypto::ledger::durable::paper::equity::{
    capacity::{Book, Event, Leg, Limits, Row},
    ladder::{Charges, Reason::*, Review, Tier::*, scenario},
    sizing::{Long, Scale},
};

const MON: u64 = 1_798_416_000 * NS;
const D: u64 = 86400 * NS;
const W: u64 = 7 * D;
const X: Long = Long {
    lots: 1_000_000,
    entry_cents: 10_000_000,
    stop_cents: 9_800_000,
    slip_cents: 20_000,
    target_cents: 11_000_000,
    fees_bps: Some([20, 0]),
};
const L: Limits = Limits {
    bps: 100,
    scale: Scale::Full,
};
fn run(p: &[(u64, u128)], lots: u64) -> Review {
    let marks: Vec<_> = p
        .iter()
        .enumerate()
        .map(|(i, &(dt, e))| (i as u64 + 1, MON + dt, e))
        .collect();
    scenario(&marks, Charges::default(), Long { lots, ..X }).unwrap()
}

#[test]
fn tiers() {
    for h in [OPEN, u128::MAX / 10000 * 10000] {
        for (k, before, at) in [
            (300, Normal, Caution),
            (500, Caution, Defensive),
            (800, Defensive, Restricted),
            (1000, Restricted, Halted),
            (1500, Halted, Critical),
        ] {
            let edge = h - h / 10000 * k;
            for (e, want) in [(edge + 1, before), (edge, at), (edge - 1, at)] {
                let r = run(&[(0, h), (W, e)], 1);
                assert_eq!((r.view.current, r.view.tier), (want, want));
                assert_eq!(r.fits(), want < Halted);
            }
        }
    }
    for (e, budget) in [
        (10000, 25 * USD),
        (9700, 181875 * USD / 10000),
        (9500, 11875 * USD / 1000),
        (9200, 575 * USD / 100),
        (9000, 0),
        (8500, 0),
    ] {
        let r = run(&[(0, OPEN), (W, e * USD)], 1);
        assert_eq!(r.view.budget, budget);
        assert_eq!(r.estimate.budget, budget);
    }
    let big = run(&[(0, u128::MAX)], 1);
    assert_eq!(big.view.budget, u128::MAX / 400);
    assert_eq!(big.max_lots, Some(u64::MAX));
    assert!(big.fits());
    println!("PASS ladder six tiers and 30 atom boundaries");
}

#[test]
fn windows() {
    for (n, cut) in [(150u128, 9850), (300, 9700)] {
        for e in [cut * USD + 1, cut * USD, cut * USD - 1] {
            let r = run(&[(0, OPEN), (1, e)], 1);
            let p = if n == 150 { r.view.day } else { r.view.week };
            assert_eq!(p.halted, e <= cut * USD);
            assert_eq!(p.room, Some(e.saturating_sub(cut * USD)));
        }
    }
    let x = run(&[(0, OPEN + 1), (1, 9850 * USD + 1)], 1);
    assert!(!x.view.day.halted);
    assert_eq!(x.day_left, Some(0));
    assert_eq!(x.max_lots, Some(0));
    assert!(run(&[(0, OPEN + 1), (1, 9850 * USD)], 1).view.day.halted);
    let x = run(&[(0, OPEN), (1, 9700 * USD), (2, OPEN)], 1);
    assert!(x.reasons.contains(&DayHalt) && x.reasons.contains(&WeekHalt));
    assert_eq!((x.view.current, x.view.tier), (Normal, Caution));
    let x = run(&[(0, OPEN), (1, 9700 * USD), (D, OPEN)], 1);
    assert!(!x.view.day.halted && x.view.week.halted);
    let x = run(&[(0, OPEN), (1, 9700 * USD), (W, OPEN)], 1);
    assert!(x.fits());
    assert_eq!(x.view.tier, Caution);
    println!("PASS ladder exact day week thresholds and independent rollover");
}

#[test]
fn restrict() {
    let r = run(&[(0, OPEN), (1, 9800 * USD), (2, 8400 * USD)], 1);
    for why in [Drawdown, DayHalt, WeekHalt, Trade, DayRoom, WeekRoom] {
        assert!(r.reasons.contains(&why))
    }
    assert_eq!(r.view.tier, Critical);
    let y = run(&[(0, OPEN), (1, 8400 * USD), (W, 11000 * USD)], 1);
    assert_eq!(
        (y.view.high, y.view.current, y.view.tier),
        (11000 * USD, Normal, Critical)
    );
    assert_eq!(y.max_lots, Some(0));
    assert_eq!(run(&[(0, OPEN), (1, 0)], 1).view.tier, Critical);
    let late = run(&[(1, OPEN), (2, OPEN)], 1);
    assert!(late.reasons.contains(&MissingDay) && late.reasons.contains(&MissingWeek));
    assert_eq!(late.max_lots, None);
    let t = run(&[(0, OPEN), (1, 9700 * USD), (W + 1, OPEN)], 1);
    assert!(t.view.day.halted && t.view.week.halted);
    assert_eq!(t.max_lots, None);
    let t = run(&[(0, OPEN), (W - 1, OPEN)], 1);
    assert_eq!(
        (t.view.day.opening, t.view.week.opening),
        (None, Some(OPEN))
    );
    println!("PASS ladder skipped tiers sticky critical and missing openings");
}

#[test]
fn maximum() {
    for (dt, e, n) in [(W, 9700, 757812), (1, 9870, 833333), (D, 9710, 416666)] {
        let p = [(0, OPEN), (dt, e * USD)];
        let ok = run(&p, n);
        let no = run(&p, n + 1);
        assert!(ok.fits() && !no.fits());
        assert_eq!(ok.max_lots, Some(n));
        assert_eq!(no.max_lots, Some(n));
        assert_eq!(no.proposal.lots, n + 1);
    }
    let r = run(&[(0, OPEN), (1, 9870 * USD)], X.lots);
    assert_eq!(r.estimate.budget, 24675 * USD / 1000);
    assert_eq!(r.day_left, Some(20 * USD));
    assert_eq!(r.reasons, vec![DayRoom]);
    let r = run(&[(0, OPEN), (W, 9700 * USD)], X.lots);
    assert_eq!(r.reasons, vec![Trade]);
    assert_eq!(r.proposal, X);
    println!(
        "PASS ladder {:?} budget={} lots={} max={} rejected unchanged",
        r.view.tier,
        r.view.budget,
        r.proposal.lots,
        r.max_lots.unwrap()
    );
}

#[test]
fn capacity() {
    let marks = [(1, MON, OPEN), (2, MON + 1, 9870 * USD)];
    let held = Charges {
        pending: 3 * USD,
        open: 9 * USD,
        additional: 4 * USD,
    };
    let r = scenario(&marks, held, X).unwrap();
    assert_eq!(r.day_left, Some(13 * USD));
    assert_eq!(r.week_left, Some(163 * USD));
    assert_eq!(r.aggregate_left, 867 * USD / 10);
    assert_eq!(r.max_lots, Some(0));
    assert!(r.reasons.contains(&Occupied) && r.reasons.contains(&DayRoom));
    let used = Charges {
        pending: u128::MAX,
        ..held
    };
    let r = scenario(&marks, used, X).unwrap();
    assert!(r.reasons.contains(&Aggregate));
    assert_eq!((r.aggregate_left, r.day_left), (0, Some(0)));
    let huge = run(&[(0, OPEN)], 12_000_000);
    for why in [Trade, Cash, Aggregate, DayRoom] {
        assert!(huge.reasons.contains(&why))
    }
    println!("PASS ladder pending open and additional marked loss separated");
}

#[test]
fn invalid() {
    let row = (1, MON, OPEN);
    for input in [
        &[][..],
        &[(2, MON, OPEN)],
        &[(1, 0, OPEN)],
        &[row, (2, MON, OPEN)],
        &[row, (2, MON - 1, OPEN)],
        &[row, (3, MON + 1, OPEN)],
    ] {
        assert!(scenario(input, Charges::default(), X).is_err())
    }
    for x in [
        Long {
            fees_bps: None,
            ..X
        },
        Long { lots: 0, ..X },
        Long {
            stop_cents: X.entry_cents,
            ..X
        },
    ] {
        assert!(scenario(&[row], Charges::default(), x).is_err())
    }
    println!("PASS ladder invalid path and malformed terms refused");
}

#[test]
fn historical() {
    let _lock = FORK.read().unwrap();
    let rows = super::series(40000, 100 * USD, 0);
    let l = Lab::new();
    let mut pol = policy();
    pol.opening = 100 * USD;
    let mut h = l.open(pol.clone(), None).unwrap();
    for s in &rows {
        h.record(s).unwrap();
        let r = h.last().unwrap().unwrap();
        assert_eq!((r.ladder.high, r.ladder.equity), (r.high(), r.equity()));
        assert_eq!((r.ladder.day.opening, r.ladder.week.opening), (None, None));
    }
    let saved = l.bytes();
    let last = h.last().unwrap();
    assert_eq!(last.unwrap().ladder.tier, Defensive);
    drop(h);
    let h = l.open(pol, Some(&rows)).unwrap();
    assert_eq!(h.last().unwrap(), last);
    assert_eq!(l.bytes(), saved);
    println!("PASS ladder historical equity replay unchanged journals");
}

#[test]
fn linked() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let mut a = fixture::scenario();
    a.genesis.ledger.cash_usd_atoms = OPEN;
    let p = PaperCoordinator::create(l.0.join("paper"), a.genesis).unwrap();
    let mut w = wallet(0);
    w.observed_ns = MON;
    let obs = p
        .equity_sample(
            w,
            Bid {
                session: 42,
                publication: 5,
                sequence: 4,
                received: MON,
                exchange: MON,
                book: MON,
                now: MON,
                until: MON + NS,
                cents: 10_000_000,
                size_e8: 2_000_000,
            },
        )
        .unwrap();
    let mut h = l.open(policy(), None).unwrap();
    h.record(&obs).unwrap();
    let mut b = Book::create(&mut h, L).unwrap();
    let first = b.review_long(&obs, X).unwrap();
    assert!(first.fits());
    assert_eq!(first.max_lots, Some(1041666));
    println!(
        "PASS ladder {:?} budget={} loss={} max={} fits",
        first.view.tier,
        first.view.budget,
        first.estimate.loss,
        first.max_lots.unwrap()
    );
    assert!(b.review_long(&samples(40000)[0], X).is_err());
    let row = |sequence, event| Row {
        sequence,
        order: 45,
        event,
    };
    b.record(row(1, Event::Reserve(X))).unwrap();
    let r = b.review_long(&obs, X).unwrap();
    assert_eq!(
        (r.max_lots, r.aggregate_left, r.day_left),
        (Some(0), 76 * USD, Some(126 * USD))
    );
    b.record(row(
        2,
        Event::Fill {
            leg: Leg::Entry,
            execution: 1,
            cash: 2,
            lots: 400000,
        },
    ))
    .unwrap();
    let r = b.review_long(&obs, X).unwrap();
    assert_eq!(r.aggregate_left, 76 * USD);
    assert_eq!((r.day_left, r.max_lots), (None, None));
    assert!(r.reasons.contains(&MissingMark) && r.reasons.contains(&ProtectionGap));
    b.record(row(3, Event::Cancelled { remaining: 1 })).unwrap();
    assert!(b.review_long(&obs, X).unwrap().reasons.contains(&Conflict));
    println!("PASS ladder reservation review blocks overlap gap and conflict");
}

use super::{
    Asset, FORK, Lab, Marks, NS, OPEN, PaperCoordinator, Time, Wallet, fixture, fs, policy, tape,
    wallet,
};
use riskrt_crypto::{
    Policy, Reject,
    ledger::durable::paper::{
        MarketMark,
        equity::{
            History, Sample,
            capacity::{Book, Event, Leg, Limits, Row as Action, bracket::*},
            ladder::Reason,
            sizing::Scale,
        },
        portfolio::{Evidence, Outside, Row},
    },
};
const MON: u64 = 1_798_416_000 * NS;
const L: Limits = Limits {
    bps: 100,
    scale: Scale::Full,
};
const ASK: u64 = 10_000_001;
const DEPTH: [u64; 2] = [2_000_000; 2];

struct Desk {
    p: PaperCoordinator,
    m: Marks,
    w: Wallet,
    t: Time,
    e: Evidence,
    slip: u64,
}
fn marks(t: Time, depth: [u64; 2]) -> Marks {
    let mut m = tape();
    let wall = t.wall;
    let [bid, ask] = depth;
    let row = format!(
        "SPOT1 n=6 product=BTC-USD stream=9 session=42 sequence=5 receive_ns={wall} exchange_ns={wall} price_dp=8 size_dp=8 frame=Update state=quote bid_e8=10000000000000 bid_size_e8={bid} ask_e8=10000001000000 ask_size_e8={ask} book_age_ns=0 ttl_ns=1000000000\n"
    );
    m.push(row.as_bytes(), t).unwrap();
    m
}
impl Desk {
    fn new(l: &Lab, depth: [u64; 2], wall: u64, edit: impl FnOnce(&mut Policy)) -> Self {
        let mut a = fixture::scenario().genesis;
        a.ledger.cash_usd_atoms = OPEN;
        edit(&mut a.policy);
        let units = a.policy.products[&Asset::Btc].units;
        let p = PaperCoordinator::create(l.0.join("paper"), a).unwrap();
        let t = Time { wall, mono: wall };
        let m = marks(t, depth);
        let mut w = wallet(0);
        w.cut.market = 6;
        w.observed_ns = wall;
        let e = Evidence {
            cut: w.cut.clone(),
            observed: wall / NS,
            complete: true,
            cash: OPEN,
            held: 0,
            rows: vec![Row {
                asset: Asset::Btc,
                symbol: "BTC-USD".into(),
                units,
                settled: 0,
                held: 0,
                mark: MarketMark {
                    units,
                    ticks: ASK,
                    observed_at: wall / NS,
                },
            }],
            open: vec![],
            outside: None,
        };
        Self {
            p,
            m,
            w,
            t,
            e,
            slip: 20000,
        }
    }
    fn anchor(&mut self, l: &Lab) -> (Sample, History) {
        let s = self
            .m
            .paper_equity(&self.p, self.w.clone(), self.t)
            .unwrap();
        let mut h = l.open(policy(), None).unwrap();
        h.record(&s).unwrap();
        (s, h)
    }
    fn read(&mut self, b: &Book<'_>, x: &Plan) -> Result<Report, Hold> {
        self.m.review_bracket(
            &self.p,
            b,
            self.w.clone(),
            self.t,
            Checks {
                portfolio: &self.e,
                slip_cents: self.slip,
            },
            x,
        )
    }
}
fn setup(l: &Lab) -> (Desk, Sample, History) {
    let mut d = Desk::new(l, DEPTH, MON, |_| {});
    let (s, h) = d.anchor(l);
    (d, s, h)
}
fn plan(id: u128, lots: u64) -> Plan {
    let mut cut = wallet(0).cut;
    cut.market = 6;
    let entry = id + 1;
    let sell = |i, j, cents| Sell {
        id: i,
        parent: entry,
        sibling: j,
        reduce_only: true,
        lots,
        cents,
    };
    Plan {
        id,
        history: 1201,
        cut,
        session: 42,
        sequence: 5,
        expires_ns: MON + NS,
        ask_cents: ASK,
        ask_e8: DEPTH[1],
        entry,
        lots,
        limit_cents: 10_000_000,
        stop: sell(id + 2, id + 3, 9_800_000),
        target: sell(id + 3, id + 2, 11_000_000),
    }
}
fn bytes(l: &Lab) -> Vec<Vec<u8>> {
    [
        "paper",
        "a/equity.bin",
        "b/equity.bin",
        "a/capacity.bin",
        "b/capacity.bin",
    ]
    .map(|p| fs::read(l.0.join(p)).unwrap())
    .into()
}

#[test]
fn replay() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, s, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let before = bytes(&l);
    let query = |d: &mut Desk, b: &Book<'_>| {
        [plan(10, 50000), plan(20, 45455), plan(30, 45454)].map(|x| d.read(b, &x).unwrap())
    };
    let reports = query(&mut d, &b);
    let [a, z, y] = &reports;
    assert!(
        a.risk.fits() && !a.fits() && a.impact.restrictions.contains(&Reject::OrderNotionalLimit)
    );
    assert_eq!(a.plan, plan(10, 50000));
    assert_eq!(z.blocks, [Block::TargetCap]);
    assert!(z.impact.restrictions.is_empty() && !z.fits() && y.fits());
    assert!(reports.iter().all(|r| r.max_lots == Some(45454)));
    assert_eq!(y.stop_loss, 1504442012000000000);
    assert_eq!(y.target_net - y.impact.required_atoms, 4035400600000000000);
    assert_eq!(b.state().unwrap().order, 0);
    assert_eq!(d.p.status().unwrap().approval_count, 0);
    drop(b);
    drop(h);
    drop(d.p);
    d.m = marks(d.t, DEPTH);
    d.p = PaperCoordinator::recover(l.0.join("paper"), &policy().scope).unwrap();
    let mut h = l.open(policy(), Some(&[s])).unwrap();
    let b = Book::recover(&mut h, L, &[]).unwrap();
    assert_eq!(query(&mut d, &b), reports);
    assert_eq!(before, bytes(&l));
    drop(b);
    assert!(
        Book::recover(
            &mut h,
            Limits {
                scale: Scale::Frozen,
                ..L
            },
            &[]
        )
        .is_err()
    );
    println!(
        "PASS bracket request=50000 rejected max=45454 next refused loss={} replay unchanged",
        y.stop_loss
    )
}

#[test]
fn rounding() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let mut d = Desk::new(&l, DEPTH, MON, |p| {
        p.max_gross_position_cents = 300000;
        let a = p.products.get_mut(&Asset::Btc).unwrap();
        a.max_order_lots = 2000000;
        a.max_order_cents = 300000;
        a.max_position_cents = 300000;
    });
    let (_, mut h) = d.anchor(&l);
    let b = Book::create(&mut h, L).unwrap();
    let ok = d.read(&b, &plan(10, 757999)).unwrap();
    let no = d.read(&b, &plan(20, 758000)).unwrap();
    assert!(ok.fits() && no.risk.fits() && !no.fits());
    assert_eq!(no.blocks, [Block::Trade]);
    assert_eq!(no.max_lots, Some(757999));
    assert_eq!(ok.stop_loss, 24997301022000000000);
    assert_eq!(no.stop_loss, 25007324000000000000);
    println!(
        "PASS bracket rounded fee max=757999 loss={} next={}",
        ok.stop_loss, no.stop_loss
    )
}

#[test]
fn invalid() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let original = bytes(&l);
    for i in 0..23 {
        let mut x = plan(10, 100);
        match i {
            0 => x.id = 0,
            1 => x.stop.id = x.target.id,
            2 => x.entry = x.id,
            3 => x.stop.sibling = x.entry,
            4 => x.target.sibling = 0,
            5 => x.target.parent += 1,
            6 => x.stop.parent += 1,
            7 => x.stop.reduce_only = false,
            8 => x.target.reduce_only = false,
            9 => x.target.lots -= 1,
            10 => x.stop.lots += 1,
            11 => x.stop.cents = x.limit_cents,
            12 => x.stop.cents = d.slip,
            13 => x.target.cents = ASK,
            14 => x.limit_cents = ASK,
            15 => x.session += 1,
            16 => x.sequence += 1,
            17 => x.history += 1,
            18 => x.expires_ns = MON,
            19 => x.expires_ns += 1,
            20 => x.ask_e8 += 1,
            21 => x.cut.policy += 1,
            _ => x.cut.scope.portfolio_id.push('x'),
        }
        assert!(d.read(&b, &x).is_err(), "case {i}")
    }
    assert!(d.read(&b, &plan(1, 0)).is_err());
    let mut x = plan(10, u64::MAX);
    x.target.cents = u64::MAX;
    assert!(matches!(d.read(&b, &x), Err(Hold::Overflow)));
    d.slip = 0;
    assert!(matches!(d.read(&b, &plan(1, 1)), Err(Hold::Terms)));
    assert_eq!(original, bytes(&l));
    println!("PASS bracket malformed links prices versions expiry and overflow held")
}

#[test]
fn external() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(&mut h, L).unwrap();
    let e = d.e.clone();
    for i in 0..9 {
        d.e = e.clone();
        match i {
            0 => d.e.observed -= 1,
            1 => d.e.cut.journal += 1,
            2 => d.e.complete = false,
            3 => d.e.cash -= 1,
            4 => d.e.rows[0].mark.ticks += 1,
            5 => d.e.rows[0].mark.observed_at -= 1,
            6 => d.e.rows.clear(),
            7 => d.e.outside = Some(Outside::Derivative),
            _ => d.e.rows[0].held += 1,
        }
        assert!(d.read(&b, &plan(10, 1)).is_err(), "case {i}")
    }
    d.e = e;
    d.w.complete = false;
    assert!(d.read(&b, &plan(10, 1)).is_err());
    println!("PASS bracket independent portfolio and wallet mismatches held")
}

#[test]
fn market() {
    let _lock = FORK.read().unwrap();
    for end in [false, true] {
        let l = Lab::new();
        let (mut d, _, mut h) = setup(&l);
        let b = Book::create(&mut h, L).unwrap();
        let x = plan(1, 1);
        assert!(d.read(&b, &x).unwrap().fits());
        if end {
            let row = format!(
                "SPOT1 n=7 product=BTC-USD stream=9 session=42 sequence=6 receive_ns={MON} exchange_ns={MON} price_dp=8 size_dp=8 frame=Heartbeat state=invalid reason=End\n"
            );
            d.m.push(row.as_bytes(), d.t).unwrap();
        } else {
            d.t.mono += NS
        }
        assert!(matches!(d.read(&b, &x), Err(Hold::Market)));
    }
    println!("PASS bracket invalidation and monotonic expiry invalidate prior fit")
}

#[test]
fn depth() {
    let _lock = FORK.read().unwrap();
    for (depth, why) in [([17, 40], Block::BidDepth), ([40, 17], Block::AskDepth)] {
        let l = Lab::new();
        let mut d = Desk::new(&l, depth, MON, |_| {});
        let (_, mut h) = d.anchor(&l);
        let b = Book::create(&mut h, L).unwrap();
        for lots in 1..=41 {
            let mut x = plan(100 * u128::from(lots), lots);
            x.ask_e8 = depth[1];
            let r = d.read(&b, &x).unwrap();
            assert_eq!(r.max_lots, Some(17));
            assert_eq!(r.fits(), lots <= 17);
            assert_eq!(r.blocks.contains(&why), lots > 17)
        }
    }
    println!("PASS bracket both depth limits across 82 sizes")
}

#[test]
fn limits() {
    let _lock = FORK.read().unwrap();
    for i in 0..5 {
        let l = Lab::new();
        let mut d = Desk::new(&l, DEPTH, MON + u64::from(i == 4), |p| match i {
            0 => p.enabled = false,
            1 => p.max_price_deviation_bps = 0,
            2 => p.max_gross_position_cents = 1,
            3 => p.products.get_mut(&Asset::Btc).unwrap().max_position_cents = 1,
            _ => (),
        });
        let (_, mut h) = d.anchor(&l);
        let b = Book::create(&mut h, L).unwrap();
        let r = d.read(&b, &plan(10, 10)).unwrap();
        assert!(!r.fits());
        assert_eq!(r.max_lots, [Some(0), Some(0), Some(9), Some(9), None][i]);
        if i == 4 {
            assert!(r.risk.reasons.contains(&Reason::MissingDay))
        } else {
            assert!(!r.impact.restrictions.is_empty())
        }
    }
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let b = Book::create(
        &mut h,
        Limits {
            scale: Scale::Frozen,
            ..L
        },
    )
    .unwrap();
    let r = d.read(&b, &plan(10, 1)).unwrap();
    assert!(!r.fits() && r.max_lots == Some(0));
    println!("PASS bracket disabled collar gross position and missing UTC openings")
}

#[test]
fn busy() {
    let _lock = FORK.read().unwrap();
    let l = Lab::new();
    let (mut d, _, mut h) = setup(&l);
    let mut b = Book::create(&mut h, L).unwrap();
    let a = d.read(&b, &plan(10, 1000)).unwrap();
    assert!(a.fits());
    let other = plan(20, 1000);
    b.record(Action {
        order: 11,
        sequence: 1,
        event: Event::Reserve(a.risk.proposal),
    })
    .unwrap();
    let r = d.read(&b, &other).unwrap();
    assert!(!r.fits() && r.max_lots == Some(0));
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
    let r = d.read(&b, &other).unwrap();
    assert!(!r.fits() && r.max_lots.is_none());
    assert!(r.risk.reasons.contains(&Reason::ProtectionGap));
    println!("PASS bracket occupied and partially filled book blocked")
}

#[path = "bracket/decisions.rs"]
mod decisions_cases;

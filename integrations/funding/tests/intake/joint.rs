use super::*;
use crate::linear_case::{self, C, D, T};
use riskrt_crypto::{
    USD_ATOMS_PER_DOLLAR as USD,
    collateral::durable::packages::fees::{
        Statement,
        registry::{
            self, Claim, Policy,
            cash::{Anchor, Balance, Line},
        },
    },
    funding::{Movement, Payment, State},
};
use riskrt_funding::joint::{Account, Cut, Error as Bad, Fees, Step};

const AS_OF: u64 = 1_300_000_000_007;
const NET: i128 = -36_400_000_000_000_000;
const END: u128 = 963_600_000_000_000_000;

fn read_case(id: &str) {
    let l = common::Lab::new();
    let (_, issuer, x) = linear_case::setup(&l);
    let (cfg, _, _) = linear_case::data(l.cp.clone());
    let saved = l.bytes();
    let report = issuer.linear_fees(T, linear_case::evidence(&x)).unwrap();
    drop(issuer);
    let archive = [Claim::linear(
        &cfg,
        &l.primary.0,
        T,
        linear_case::evidence(&x),
        report.checkpoint(),
    )
    .unwrap()];
    let scope = x.0.cut.scope.clone();
    let policy = Policy {
        scope: scope.clone(),
        history: 500,
        sources: [11, 22],
        max_rows: 6,
    };
    let (p, q) = (common::Temp::new(), common::Temp::new());
    let mut fees = registry::Registry::create(&p.0, &q.0, policy.clone()).unwrap();
    assert!(fees.register(&archive[0]).unwrap());
    drop(fees);
    let lines: Vec<_> =
        x.1.rows
            .into_iter()
            .map(|cash| Line {
                approval: (73, 1),
                cash,
            })
            .collect();
    let fee_account = Statement {
        cut: Balance {
            scope: scope.clone(),
            history: 500,
            sources: [11, 22],
            packages: 1,
            version: 7,
            as_of_ns: AS_OF,
            opening: USD,
            closing: END - 1,
        },
        source: 33,
        currency: "USD".into(),
        scale: 18,
        state: State::Settled,
        debit: D as u128,
        credit: C as u128,
        rows: lines.clone(),
    };
    let a = Anchor {
        source: 55,
        version: 8,
        opening: USD,
        max_age_ns: 10,
    };
    let mut series = series();
    series.first.funding_source = 44;
    let w = &mut series.first.window;
    w.scope = scope.clone();
    w.contract = x.0.cut.contract;
    w.after = 100;
    w.through = 1000;
    w.interval = 300;
    let key = |n| SigningKey::from_bytes(&[n; 32]).verifying_key().to_bytes();
    let trust = Trust::new(series, key(11), key(22)).unwrap();
    let [u, v, y, z] = [P, M, P2, M2].map(|s| {
        s.replace(
            "11 22 paper paper a1 p1",
            "44 22 paper synthetic-paper account-1 basis-paper",
        )
        .replace("172800", "100")
        .replace("201600", "400")
        .replace("230400", "700")
        .replace("259200", "1000")
        .replace("288000", "1300")
        .replace("28800", "300")
        .replace("m3", id)
    });
    let first = Delivery {
        after: 100,
        through: 1000,
        funding: signed(&u, 11),
        cash: signed(&v, 22),
    };
    let next = Delivery {
        after: 700,
        through: 1300,
        funding: signed(&y, 11),
        cash: signed(&z, 22),
    };
    let lab = Lab::new();
    let mut r = Registry::create(&lab.0, &lab.1, trust.clone()).unwrap();
    assert_eq!(r.ingest(first, 1300).unwrap(), 3);
    assert_eq!(r.ingest(next, 1300).unwrap(), 1);
    assert_eq!(r.ingest(next, 1300).unwrap(), 0);
    let paths = [
        p.0.join("fees.bin"),
        q.0.join("fees.bin"),
        lab.0.join("events.bin"),
        lab.1.join("retained.bin"),
        lab.0.join("review.bin"),
        lab.1.join("review.bin"),
    ];
    let bytes = || paths.each_ref().map(|p| fs::read(p).unwrap());
    let before = bytes();
    let mut rows: Vec<_> = [-12500000000000001, 8750000000000000, 0, 3750000000000002]
        .into_iter()
        .zip(1..)
        .map(|(usd_atoms, i)| {
            Step::Funding(Movement {
                id: if i == 3 { id.into() } else { format!("m{i}") },
                payment: Payment {
                    id: format!("f{i}"),
                    start: 300 * i - 200,
                    end: 300 * i + 100,
                    usd_atoms,
                },
            })
        })
        .collect();
    rows.insert(3, Step::Package((73, 1), lines));
    let s = Account {
        cut: Cut {
            scope,
            fee_history: 500,
            funding_history: 1106,
            version: 8,
            as_of_ns: AS_OF,
            opening: USD,
            closing: END,
        },
        source: 55,
        currency: "USD".into(),
        scale: 18,
        state: State::Settled,
        debit: 58000000000000002,
        credit: 21600000000000002,
        rows,
    };
    let run = |r: &Registry, anchor, s: &Account, now, account: &Statement<Line, Balance>| {
        r.joint_cash(
            Fees {
                policy: &policy,
                paths: [&p.0, &q.0],
                archive: &archive,
                account,
                anchor: Anchor {
                    source: 33,
                    version: 7,
                    ..a
                },
            },
            anchor,
            s,
            now,
        )
    };
    let check = |r: &Registry, a, s: &Account, n| run(r, a, s, n, &fee_account);
    let now = AS_OF + 10;
    let read = |r: &Registry, s: &Account| check(r, a, s, now);
    if id != "m3" {
        assert!(matches!(read(&r, &s), Err(Bad::Identity)));
        assert_eq!(before, bytes());
        return;
    }
    let result = read(&r, &s).unwrap();
    assert_eq!(result.totals(), (s.debit, s.credit, NET, END));
    let pin = result.checkpoint();
    assert_eq!(
        pin,
        [
            161, 142, 162, 106, 223, 209, 113, 172, 181, 198, 67, 123, 96, 57, 115, 224, 98, 193,
            18, 62, 23, 129, 79, 203, 12, 15, 48, 175, 145, 119, 39, 179
        ]
    );
    drop(r);
    let mut r = Registry::recover(&lab.0, &lab.1, trust, 4, 1300, &[first, next]).unwrap();
    let rebuilt = read(&r, &s).unwrap();
    assert_eq!(result, rebuilt);
    rebuilt.verify(&pin).unwrap();
    assert!(rebuilt.verify(&pin[1..]).is_err());
    assert!(check(&r, a, &s, now + 1).is_err());
    assert!(check(&r, a, &s, AS_OF - 1).is_err());
    for sec in [1299, 1600] {
        let at = sec * 1_000_000_000u64;
        let mut b = s.clone();
        let mut c = fee_account.clone();
        b.cut.as_of_ns = at;
        c.cut.as_of_ns = at;
        assert!(matches!(run(&r, a, &b, at, &c), Err(Bad::Coverage)));
    }
    for i in 0..17 {
        let mut b = s.clone();
        match i {
            0 => b.cut.scope.portfolio_id.push('x'),
            1 => b.cut.version += 1,
            2 => b.cut.as_of_ns += 1,
            3 => b.cut.fee_history += 1,
            4 => b.cut.funding_history += 1,
            5 => b.cut.opening += 1,
            6 => b.cut.closing += 1,
            7 => b.state = State::Pending,
            8 => b.currency = "USDC".into(),
            9 => b.scale = 8,
            10 => b.source = 33,
            11 => {
                b.debit += 1;
                b.credit += 1
            }
            12 => {
                b.rows.remove(2);
            }
            13 => b.rows.swap(0, 1),
            14 => b.rows[2] = b.rows[1].clone(),
            15 => {
                if let Step::Package(_, lines) = &mut b.rows[3] {
                    lines[1].cash.id += 1
                }
            }
            _ => {
                if let Step::Funding(m) = &mut b.rows[0] {
                    m.payment.usd_atoms += 1
                }
            }
        }
        assert!(read(&r, &b).is_err(), "mutation {i}");
    }
    let mut b = s.clone();
    b.rows.swap(3, 4);
    let changed = read(&r, &b).unwrap();
    assert_eq!(changed.totals(), result.totals());
    assert!(changed.verify(&pin).is_err());
    for opening in [NET.unsigned_abs(), u128::MAX] {
        let mut b = s.clone();
        if opening == u128::MAX {
            b.rows.swap(3, 4)
        }
        b.cut.opening = opening;
        b.cut.closing = opening.checked_add_signed(NET).unwrap();
        assert!(matches!(
            check(&r, Anchor { opening, ..a }, &b, now),
            Err(Bad::Overflow)
        ));
    }
    assert_eq!(before, bytes());
    assert_eq!(saved, l.bytes());
    let correction = y.replace("settled", "correction");
    assert!(matches!(
        r.ingest(
            Delivery {
                funding: signed(&correction, 11),
                ..next
            },
            1300
        ),
        Err(Error::ManualReview)
    ));
    let stopped = bytes();
    assert!(matches!(read(&r, &s), Err(Bad::Suspended)));
    assert_eq!(stopped, bytes());
    println!("PASS joint USD18 closing={END} net={NET} replay, bounds and suspension");
}
#[test]
fn recovery() {
    read_case("m3")
}
#[test]
fn zero_collision() {
    read_case("31");
    read_case("031");
    println!("PASS joint duplicate zero refused")
}

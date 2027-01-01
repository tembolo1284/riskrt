use super::*;
use crate::USD_ATOMS_PER_DOLLAR as USD;
const E: u128 = 10_000 * USD;
const X: Long = Long {
    lots: 1,
    entry_cents: 10_000_000,
    stop_cents: 9_800_000,
    slip_cents: 20_000,
    target_cents: 11_000_000,
    fees_bps: Some([20, 0]),
};

#[test]
fn fee_boundary() {
    let x = Long {
        entry_cents: 2,
        stop_cents: 1,
        slip_cents: 0,
        fees_bps: Some([1, 1]),
        ..X
    };
    let e = 100_030_000 * 400u128;
    let a = calculate(e, x, Scale::Full).unwrap();
    assert_eq!(
        (a.entry_fee, a.exit_fee, a.loss, a.max_lots),
        (20_000, 10_000, 100_030_000, 1)
    );
    assert_eq!(a.outcome, Outcome::WithinModel);
    assert_eq!(calculate(e - 1, x, Scale::Full).unwrap().max_lots, 0);
    assert_eq!(calculate(e + 1, x, Scale::Full).unwrap().max_lots, 1);
    let y = Long {
        fees_bps: Some([1, 2]),
        ..x
    };
    assert_eq!(
        calculate(e, y, Scale::Full).unwrap().outcome,
        Outcome::TradeBudget
    );
}

#[test]
fn invalid_inputs() {
    use Failure::*;
    let f = |x| calculate(E, x, Scale::Full);
    assert!(matches!(f(Long { lots: 0, ..X }), Err(ZeroLots)));
    assert!(matches!(
        f(Long {
            fees_bps: None,
            ..X
        }),
        Err(MissingFees)
    ));
    for fees in [[10001, 0], [0, 10001]] {
        assert!(matches!(
            f(Long {
                fees_bps: Some(fees),
                ..X
            }),
            Err(FeeRate)
        ));
    }
    for x in [
        Long { stop_cents: 0, ..X },
        Long {
            slip_cents: X.stop_cents,
            ..X
        },
        Long {
            stop_cents: X.entry_cents,
            ..X
        },
        Long {
            target_cents: X.entry_cents,
            ..X
        },
        Long {
            entry_cents: 0,
            ..X
        },
    ] {
        assert!(matches!(f(x), Err(Prices)));
    }
}

#[test]
fn extremes() {
    assert_eq!(
        Scale::ThreeQuarters.budget(u128::MAX),
        638029437976759618993827388934565396
    );
    let x = Long {
        lots: u64::MAX,
        ..X
    };
    assert_eq!(
        calculate(u128::MAX, x, Scale::Full).unwrap().max_lots,
        u64::MAX
    );
    let huge = Long {
        entry_cents: 100_000_000_000,
        target_cents: u64::MAX,
        fees_bps: Some([10000, 0]),
        ..x
    };
    assert!(matches!(
        calculate(u128::MAX, huge, Scale::Full),
        Err(Failure::Overflow)
    ));
    assert!(matches!(
        calculate(
            E,
            Long {
                entry_cents: u64::MAX - 1,
                ..huge
            },
            Scale::Full
        ),
        Err(Failure::Overflow)
    ));
}

#[test]
fn limits_and_stress() {
    let x = Long {
        lots: 9_999_000,
        stop_cents: X.entry_cents - 1,
        slip_cents: 0,
        fees_bps: Some([1, 0]),
        ..X
    };
    let f = |x| calculate(E, x, Scale::Full).unwrap();
    assert_eq!(f(x).outcome, Outcome::WithinModel);
    let next = f(Long {
        lots: x.lots + 1,
        ..x
    });
    assert_eq!((next.max_lots, next.outcome), (x.lots, Outcome::Cash));
    assert_eq!(
        f(Long {
            lots: 10_000_000,
            ..X
        })
        .outcome,
        Outcome::Both
    );
    let gap = f(Long {
        lots: 1_041_666,
        slip_cents: 2_000_000,
        ..X
    });
    assert_eq!(gap.outcome, Outcome::TradeBudget);
    let no_proceeds = gap.principal + gap.entry_fee;
    assert!(no_proceeds > gap.loss && gap.loss > gap.budget);
}

#[test]
fn independent_bounds() {
    for (s, m) in [
        (Scale::Full, 10000u128),
        (Scale::ThreeQuarters, 7500),
        (Scale::Half, 5000),
        (Scale::Quarter, 2500),
        (Scale::Frozen, 0),
    ] {
        for e in [1, E - 1, E, E + 1, 9700 * USD, 9500 * USD, 9200 * USD] {
            for [b, a] in [[0, 0], [1, 1], [20, 0], [10, 10], [9999, 10000]] {
                let x = Long {
                    fees_bps: Some([b, a]),
                    ..X
                };
                let r = calculate(e, x, s).unwrap();
                let cap = e * 25 * m / 100_000_000;
                let cost = 100_000_000_000 * (10000 + u128::from(b));
                let loss = cost - 97_800_000_000 * (10000 - u128::from(a));
                assert_eq!((r.budget, r.loss_per_lot), (cap, loss));
                let n = u128::from(r.max_lots);
                assert!(n * loss <= cap && n * cost <= e);
                assert!((n + 1) * loss > cap || (n + 1) * cost > e);
                if s == Scale::Frozen {
                    assert_eq!(r.outcome, Outcome::Frozen)
                }
            }
        }
    }
}

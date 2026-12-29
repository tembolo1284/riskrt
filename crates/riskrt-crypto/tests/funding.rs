#[path = "support/funding.rs"]
mod support;
use riskrt_crypto::{LedgerEnvironment, LinearContractKind, funding::*};
use support::{Case, sample};
const GOLD: &str = include_str!("support/funding-v1.txt");

fn run((c, p, m): &Case) -> Result<Review, Error> {
    reconcile(c, 259200, p, m)
}
fn sync(x: &mut Case) {
    x.1.window = x.0.window.clone();
    x.2.window = x.0.window.clone();
}

#[test]
fn settled_signed_atoms_and_stable_replay() {
    let (c, mut p, mut m) = sample();
    let a = recover(&c, 259200, &p, &m, GOLD).unwrap();
    assert_eq!(
        (a.debit(), a.credit(), a.net()),
        (12500000000000001, 8750000000000000, -3750000000000001)
    );
    assert_eq!(a.events().len(), 3);
    assert_eq!(a.events()[2].movement.payment.usd_atoms, 0);
    p.rows.reverse();
    m.rows.rotate_right(1);
    p.rows.push(p.rows[1].clone());
    m.rows.push(m.rows[2].clone());
    assert_eq!(recover(&c, 259201, &p, &m, GOLD).unwrap(), a);
    for bad in ["", &GOLD[..GOLD.len() - 1], &format!("{GOLD}extra")] {
        assert_eq!(recover(&c, 259200, &p, &m, bad), Err(Error::Checkpoint));
    }
}

#[test]
fn same_period_key_across_windows_is_scoped() {
    let all = run(&sample()).unwrap();
    let mut x = sample();
    x.0.window.after = 201600;
    x.1.rows.remove(0);
    x.2.rows.remove(1);
    x.1.debit = 0;
    x.2.debit = 0;
    sync(&mut x);
    assert_eq!(run(&x).unwrap().events(), &all.events()[1..]);
    x.0.window.scope.account_id = "a2".into();
    sync(&mut x);
    assert_ne!(run(&x).unwrap().events()[0].key, all.events()[1].key);
}

#[test]
fn matching_rewrites_keep_the_key_but_fail_recovery() {
    let (c, mut p, mut m) = sample();
    let old = reconcile(&c, 259200, &p, &m).unwrap();
    p.rows[0].usd_atoms += 1;
    m.rows[1].payment.usd_atoms += 1;
    p.debit -= 1;
    m.debit -= 1;
    let new = reconcile(&c, 259200, &p, &m).unwrap();
    assert_eq!(new.events()[0].key, old.events()[0].key);
    assert_ne!(new.net(), old.net());
    assert_eq!(recover(&c, 259200, &p, &m, GOLD), Err(Error::Checkpoint));
    let (c, p, mut m) = sample();
    m.rows[0].id = "new".into();
    assert_eq!(recover(&c, 259200, &p, &m, GOLD), Err(Error::Checkpoint));
}

#[test]
fn complete_prefix_is_not_the_retained_window() {
    let mut x = sample();
    x.0.window.through = 230400;
    x.1.rows.pop();
    x.2.rows.remove(0);
    sync(&mut x);
    assert!(run(&x).is_ok());
    assert_eq!(
        recover(&x.0, 259200, &x.1, &x.2, GOLD),
        Err(Error::Checkpoint)
    );
}

#[test]
fn reject_ineligible_streams() {
    for state in [State::Pending, State::Forecast, State::Reversed] {
        let mut x = sample();
        x.1.state = state;
        assert_eq!(run(&x), Err(Error::Binding));
        x.1.state = State::Settled;
        x.2.state = state;
        assert_eq!(run(&x), Err(Error::Binding));
    }
    for i in 0..13 {
        let mut x = sample();
        match i {
            0 => x.0.window.scope.environment = LedgerEnvironment::Live,
            1 => x.0.window.scope.account_id.clear(),
            2 => x.0.window.contract.kind = LinearContractKind::Dated { expires_at: 500000 },
            3 => x.0.window.contract.instrument_id.venue = "other".into(),
            4 => x.0.window.contract.units.price_atoms = 0,
            5 => {
                x.0.cash_source = 11;
                x.2.source = 11
            }
            6 => {
                x.0.funding_source = 0;
                x.1.source = 0
            }
            7 => x.2.currency = "USDC".into(),
            8 => x.1.scale = 8,
            9 => x.1.source = 12,
            10 => x.2.window.scope.portfolio_id = "other".into(),
            11 => x.1.window.contract.units.quantity_scale = 4,
            _ => x.2.window.contract.instrument_id.product_id = "ETH-PERP".into(),
        }
        if i < 5 {
            sync(&mut x)
        }
        assert_eq!(run(&x), Err(Error::Binding), "{i}");
    }
}

#[test]
fn enforce_periods_and_both_sides_of_zero() {
    let (c, p, m) = sample();
    assert_eq!(reconcile(&c, 259199, &p, &m), Err(Error::Period));
    for i in [0, 28801, u64::MAX] {
        let mut x = sample();
        x.0.window.interval = i;
        sync(&mut x);
        assert_eq!(run(&x), Err(Error::Period));
    }
    let mut x = sample();
    x.1.rows.pop();
    assert_eq!(run(&x), Err(Error::Coverage));
    let mut x = sample();
    x.2.rows.remove(0);
    assert_eq!(run(&x), Err(Error::Coverage));
    let mut x = sample();
    x.1.rows[0].start += 1;
    assert_eq!(run(&x), Err(Error::Period));
    let mut x = sample();
    x.2.rows[0].payment.end += 1;
    assert_eq!(run(&x), Err(Error::Coverage));
}

#[test]
fn reject_conflicting_redelivery_and_reused_references() {
    let mut x = sample();
    let mut dup = x.1.rows[0].clone();
    dup.usd_atoms += 1;
    x.1.rows.push(dup);
    assert_eq!(run(&x), Err(Error::Conflict));
    let mut x = sample();
    let mut dup = x.2.rows[0].clone();
    dup.id = "new".into();
    x.2.rows.push(dup);
    assert_eq!(run(&x), Err(Error::Conflict));
    for id in ["", "f1", "x y", "x\n", &"a".repeat(129)] {
        let mut x = sample();
        x.1.rows[1].id = id.into();
        x.2.rows[2].payment.id = id.into();
        assert_eq!(run(&x), Err(Error::Identity));
    }
    let mut x = sample();
    x.2.rows[0].id = "m1".into();
    assert_eq!(run(&x), Err(Error::Identity));
}

#[test]
fn totals_and_rows_are_both_required() {
    let mut x = sample();
    x.2.rows[1].payment.usd_atoms += 1;
    assert_eq!(run(&x), Err(Error::Mismatch));
    let mut x = sample();
    x.2.rows[2].payment.id = "other".into();
    assert_eq!(run(&x), Err(Error::Mismatch));
    let mut x = sample();
    x.1.debit += 1;
    x.1.credit += 1;
    assert_eq!(run(&x), Err(Error::Totals));
    let mut x = sample();
    x.2.credit -= 1;
    assert_eq!(run(&x), Err(Error::Totals));
}

fn amounts(a: &[i128], debit: u128, credit: u128) -> Case {
    let mut x = sample();
    x.0.window.interval = 1;
    x.0.window.through = x.0.window.after + a.len() as u64;
    sync(&mut x);
    x.1.rows.clear();
    x.2.rows.clear();
    for (i, v) in a.iter().enumerate() {
        let start = x.0.window.after + i as u64;
        let p = Payment {
            id: format!("p{i}"),
            start,
            end: start + 1,
            usd_atoms: *v,
        };
        x.2.rows.push(Movement {
            id: format!("m{i}"),
            payment: p.clone(),
        });
        x.1.rows.push(p);
    }
    x.1.debit = debit;
    x.2.debit = debit;
    x.1.credit = credit;
    x.2.credit = credit;
    x
}

#[test]
fn checked_gross_and_asymmetric_signed_bounds() {
    let a = i128::MIN;
    let b = i128::MAX;
    let d = a.unsigned_abs();
    let c = b.unsigned_abs();
    assert_eq!(run(&amounts(&[a], d, 0)).unwrap().net(), a);
    assert_eq!(run(&amounts(&[b, b, a, 1], d, u128::MAX)).unwrap().net(), b);
    assert_eq!(run(&amounts(&[a, -1], d + 1, 0)), Err(Error::Overflow));
    assert_eq!(run(&amounts(&[b, 1], 0, c + 1)), Err(Error::Overflow));
    assert_eq!(run(&amounts(&[a, a], 0, 0)), Err(Error::Overflow));
    assert_eq!(run(&amounts(&[b, b, 2], 0, 0)), Err(Error::Overflow));
}

#[test]
fn bounded_unique_and_raw_counts() {
    let mut x = amounts(&[0; 4096], 0, 0);
    x.1.rows.extend_from_within(..);
    assert_eq!(run(&x).unwrap().events().len(), 4096);
    x.1.rows.push(x.1.rows[0].clone());
    assert_eq!(run(&x), Err(Error::Capacity));
    assert_eq!(run(&amounts(&[0; 4097], 0, 0)), Err(Error::Capacity));
}

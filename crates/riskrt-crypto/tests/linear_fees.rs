#![cfg(unix)]
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/packages.rs"]
mod seed;
use common::Lab;
use riskrt_crypto::{
    LedgerEnvironment, USD_ATOMS_PER_DOLLAR as USD,
    collateral::durable::{
        Checkpoint,
        packages::{fees::*, *},
    },
    funding::State,
};
use std::{env, fs, path::Path, process::Command};

const T: u64 = 1000;
const N: u64 = T * 1_000_000_000;
const D: i128 = 45_500_000_000_000_001;
const C: i128 = 9_100_000_000_000_000;
type Inputs = (Statement<Fee>, Statement<Cash>);
fn data(cp: Checkpoint) -> (Config, Request, Inputs) {
    let (mut c, mut r, t, _) = seed::fixture(cp);
    assert_eq!(t, T);
    let id = &r.package.change.instrument_id;
    let k = c.opening.universe.linear.get_mut(id).unwrap();
    k.units.quantity_scale = 3;
    let h = c.opening.snapshot.linear.get_mut(id).unwrap();
    h.position.units = k.units;
    h.mark.units = k.units;
    r.package.change.contracts_delta = -10;
    r.linear.post_only = false;
    let end = LegEnd {
        kind: EndKind::Cancelled,
        use_sequence: 4,
        order_id: 8,
        cancelled: 6,
        at_ns: N + 5,
        digest: [2; 32],
    };
    let cut = Cut {
        scope: r.package.scope.clone(),
        contract: k.clone(),
        approval_id: (73, 1),
        sequence: 9,
        signed_contracts: -10,
        end,
    };
    let mut fees = Statement {
        cut: cut.clone(),
        source: 11,
        currency: "USD".into(),
        scale: 18,
        state: State::Settled,
        debit: D as u128,
        credit: C as u128,
        rows: vec![],
    };
    let mut cash = Statement {
        cut,
        source: 22,
        currency: "USD".into(),
        scale: 18,
        state: State::Settled,
        debit: D as u128,
        credit: C as u128,
        rows: vec![],
    };
    for (match_id, qty, leaves, atoms) in [(3, 1, 9, -D), (1, 1, 8, 0), (2, 2, 6, C)] {
        let fill = PairFill {
            order_id: 8,
            match_id,
            qty,
            ticks: 9_100_000,
            leaves,
            timestamp_ns: N + 10 - leaves,
            taker: match_id == 3,
        };
        let id = u128::from(match_id) + 20;
        fees.rows.push(Fee { id, fill, atoms });
        cash.rows.push(Cash {
            id: id + 10,
            fee_id: id,
            match_id,
            atoms,
        });
    }
    (c, r, (fees, cash))
}
fn evidence(x: &Inputs) -> Evidence<'_> {
    Evidence {
        sources: [11, 22],
        fees: &x.0,
        cash: &x.1,
    }
}
fn setup(l: &Lab) -> (Config, Issuer, Inputs) {
    setup_at(l, 73)
}
fn setup_at(l: &Lab, h: u128) -> (Config, Issuer, Inputs) {
    let (c, mut r, mut x) = data(Checkpoint::new(&l.archive.0, h).unwrap());
    r.history = h;
    x.0.cut.approval_id.0 = h;
    x.1.cut = x.0.cut.clone();
    build(l, c, r, x)
}
fn build(l: &Lab, c: Config, r: Request, x: Inputs) -> (Config, Issuer, Inputs) {
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&r, T).unwrap().approval;
    for (role, name) in [(Role::Spot, "S"), (Role::Linear, "L")] {
        let u = w.consume(&a, &a.instruction(role), name, T).unwrap();
        w.record_paper_acceptance(&u, &format!("A{name}"), T)
            .unwrap();
    }
    let fills: Vec<_> = x.0.rows.iter().map(|a| a.fill).collect();
    w.reconcile_fills(&a, &[], &fills, T).unwrap();
    assert!(matches!(
        w.linear_fees(T, evidence(&x)),
        Err(Error::NotFinal)
    ));
    let end = x.0.cut.end;
    let spot = LegEnd {
        use_sequence: 2,
        order_id: 7,
        cancelled: 1_000_000,
        digest: [1; 32],
        ..end
    };
    w.reconcile_terminal(&a, [spot, end], N + 6).unwrap();
    (c, w, x)
}

#[test]
fn replay() {
    let _guard = SERIAL.lock().unwrap();
    if let Some(p) = env::var_os("RISKRT_R11L1_READ") {
        let cp = Checkpoint::new(env::var_os("RISKRT_R11L1_COPY").unwrap(), 73).unwrap();
        let (c, _, x) = data(cp);
        let p = Path::new(&p);
        let pin = fs::read(p.with_file_name("fees.pin")).unwrap();
        let r = c.replay_linear_fees(p, T + 10, evidence(&x), &pin).unwrap();
        assert_eq!(r.net, C - D);
        return;
    }
    let l = Lab::new();
    let (c, w, mut x) = setup(&l);
    let saved = l.bytes();
    let before = w.snapshot(T).unwrap();
    let r = w.linear_fees(T, evidence(&x)).unwrap();
    assert_eq!(
        (r.notional, r.debit, r.credit, r.net),
        (364 * USD, D as u128, C as u128, -36_400_000_000_000_001)
    );
    assert_eq!(r.rows().len(), 3);
    assert_eq!(r.rows()[0].0.fill.match_id, 3);
    x.0.rows.reverse();
    x.0.rows.push(x.0.rows[0]);
    x.1.rows.rotate_left(1);
    x.1.rows.push(x.1.rows[1]);
    assert_eq!(w.linear_fees(T, evidence(&x)).unwrap(), r);
    assert!(before.balances.active.as_ref().unwrap().frozen);
    assert_eq!(before, w.snapshot(T).unwrap());
    drop(w);
    let p = &l.primary.0;
    let pin = r.checkpoint();
    assert_eq!(pin, include_bytes!("support/linear-fees-v1.bin"));
    fs::write(p.with_file_name("fees.pin"), pin).unwrap();
    assert!(
        Command::new(env::current_exe().unwrap())
            .args(["--exact", "replay"])
            .env("RISKRT_R11L1_READ", p)
            .env("RISKRT_R11L1_COPY", &l.archive.0)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(c.replay_linear_fees(p, T, evidence(&x), pin).unwrap(), r);
    assert!(matches!(
        c.replay_linear_fees(p, T, evidence(&x), &pin[1..]),
        Err(Error::Checkpoint)
    ));
    x.1.rows[0].id = 91;
    assert!(matches!(
        c.replay_linear_fees(p, T, evidence(&x), pin),
        Err(Error::Checkpoint)
    ));
    assert_eq!(l.bytes(), saved);
    println!(
        "PASS linear fees USD18 debit={} credit={} net={} unchanged journals",
        r.debit, r.credit, r.net
    );
}

#[test]
fn refuse_edits() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (_, w, base) = setup(&l);
    let saved = l.bytes();
    let mut x;
    macro_rules! bad {
        ($err:ident, $($change:expr),+) => {{
            x = base.clone();
            $($change;)+
            assert!(matches!(w.linear_fees(T, evidence(&x)), Err(Error::$err)),
                stringify!($($change),+));
        }}
    }
    bad!(Binding, x.0.source = 22);
    bad!(Binding, x.1.currency = "USDC".into());
    bad!(Binding, x.0.scale = 8);
    bad!(Binding, x.1.state = State::Pending);
    bad!(Binding, x.0.state = State::Reversed);
    bad!(Binding, x.1.cut.end.digest[0] = 4);
    bad!(Coverage, x.0.rows.remove(1), x.1.rows.remove(1));
    bad!(Coverage, x.1.rows[0].match_id = 99);
    bad!(Mismatch, x.1.rows[1].fee_id = 99);
    bad!(Mismatch, x.1.rows[0].atoms += 1);
    bad!(Mismatch, x.0.rows[0].fill.taker = false);
    bad!(Mismatch, x.0.rows[0].fill.ticks += 1);
    bad!(Mismatch, x.0.rows[0].fill.qty += 1);
    bad!(Mismatch, x.0.rows[0].fill.order_id = 7);
    bad!(Mismatch, x.0.rows[0].fill.timestamp_ns += 1);
    bad!(Conflict, x.0.rows.push(x.0.rows[0]), x.0.rows[0].atoms += 1);
    bad!(Conflict, x.1.rows.push(x.1.rows[0]), x.1.rows[0].id += 1);
    bad!(Identity, x.1.rows[1].id = x.1.rows[0].id);
    bad!(Identity, x.0.rows[0].id = 0);
    bad!(Identity, x.0.rows[1].id = 23, x.1.rows[1].fee_id = 23);
    bad!(Totals, x.0.debit += 1, x.0.credit += 1);
    bad!(Totals, x.1.credit += 1);
    bad!(
        Capacity,
        x.1.rows.resize(2 * MAX_FILLS_PER_LEG + 1, x.1.rows[0])
    );
    for i in 0..8 {
        x = base.clone();
        let c = &mut x.0.cut;
        match i {
            0 => c.scope.environment = LedgerEnvironment::Live,
            1 => c.scope.account_id.push('x'),
            2 => c.contract.units.price_scale += 1,
            3 => c.approval_id.0 += 1,
            4 => c.sequence -= 1,
            5 => c.signed_contracts = 10,
            6 => c.end.digest[0] = 0,
            _ => c.contract.instrument_id.product_id.push('x'),
        }
        x.1.cut = c.clone();
        assert!(matches!(
            w.linear_fees(T, evidence(&x)),
            Err(Error::Binding)
        ));
    }
    for sources in [[0, 22], [11, 11], [22, 11]] {
        assert!(
            w.linear_fees(
                T,
                Evidence {
                    sources,
                    ..evidence(&base)
                }
            )
            .is_err()
        );
    }
    assert!(w.linear_fees(T - 1, evidence(&base)).is_err());
    assert_eq!(saved, l.bytes());
}

#[test]
fn exact_boundaries() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (_, w, mut x) = setup(&l);
    let mut review = |values: [i128; 3], d, b| {
        for (i, v) in values.into_iter().enumerate() {
            x.0.rows[i].atoms = v;
            x.1.rows[i].atoms = v;
        }
        x.0.debit = d;
        x.1.debit = d;
        x.0.credit = b;
        x.1.credit = b;
        w.linear_fees(T, evidence(&x))
    };
    let m = i128::MIN;
    let n = i128::MAX;
    let a = m.unsigned_abs();
    assert_eq!(review([m, 0, 0], a, 0).unwrap().net, m);
    assert_eq!(review([n, 1, m], a, a).unwrap().net, 0);
    assert!(matches!(review([m, m, 0], 0, 0), Err(Error::Overflow)));
    assert!(matches!(review([n, 1, 0], 0, a), Err(Error::Overflow)));
    assert!(matches!(review([m, -1, 0], a + 1, 0), Err(Error::Overflow)));
}

#[test]
fn reject_torn_journals() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (c, w, x) = setup(&l);
    let r = w.linear_fees(T, evidence(&x)).unwrap();
    drop(w);
    let p = &l.primary.0;
    for path in [
        p.join("commands.bin"),
        p.join("receipts.bin"),
        l.archive.0.join("checkpoints.bin"),
    ] {
        let v = fs::read(&path).unwrap();
        fs::write(&path, &v[..v.len() - 1]).unwrap();
        let saved = l.bytes();
        assert!(matches!(
            c.replay_linear_fees(p, T, evidence(&x), r.checkpoint()),
            Err(Error::Journal(_))
        ));
        assert_eq!(saved, l.bytes());
        fs::write(path, v).unwrap();
    }
}

#[path = "linear_fees/book.rs"]
mod book;

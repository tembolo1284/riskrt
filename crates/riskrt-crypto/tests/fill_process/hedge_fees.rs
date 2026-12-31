use super::*;
use fees::{Cash, Error as E, Evidence, Fee, Market, OrderCut, Statement};
use riskrt_crypto::funding::State;

const D: i128 = 45_500_000_000_000_001;
const C: i128 = 9_100_000_000_000_000;
type Data = (Statement<Fee, OrderCut>, Statement<Cash, OrderCut>);
fn ev(x: &Data) -> Evidence<'_, OrderCut> {
    Evidence {
        sources: [11, 22],
        fees: &x.0,
        cash: &x.1,
    }
}
fn data(cut: OrderCut, fills: &[PairFill], amount: i128) -> Data {
    let debit = if amount < 0 { amount.unsigned_abs() } else { 0 };
    let credit = amount.max(0) as u128;
    let mut a = Statement {
        cut: cut.clone(),
        source: 11,
        currency: "USD".into(),
        scale: 18,
        state: State::Settled,
        debit,
        credit,
        rows: vec![],
    };
    let mut b = Statement {
        cut,
        source: 22,
        currency: "USD".into(),
        scale: 18,
        state: State::Settled,
        debit,
        credit,
        rows: vec![],
    };
    for (i, &fill) in fills.iter().enumerate() {
        let id = u128::from(fill.order_id) * 10 + i as u128;
        let atoms = if i == 0 { amount } else { 0 };
        a.rows.push(Fee { id, fill, atoms });
        b.rows.push(Cash {
            id: id + 100,
            fee_id: id,
            match_id: fill.match_id,
            atoms,
        });
    }
    (a, b)
}

fn history(l: &Lab, target: Role, count: usize) -> (Config, Issuer, u64, Data, Data) {
    history_for(l, target, count, 73)
}
fn history_for(l: &Lab, target: Role, count: usize, h: u128) -> (Config, Issuer, u64, Data, Data) {
    let (raw, mut r, t) = partial_inputs(Checkpoint::new(&l.archive.0, h).unwrap());
    r.history = h;
    let c = completion_cfg(raw);
    let n = t * SEC;
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&r, t).unwrap().approval;
    let linear = target == Role::Linear;
    let (source, f, qty, ticks) = if linear {
        (Role::Spot, spot(t), -4, 9_100_000)
    } else {
        (
            Role::Linear,
            PairFill {
                qty: 4,
                leaves: 6,
                ticks: 9_100_000,
                ..spot(t)
            },
            400_000,
            9_000_000,
        )
    };
    let inst = a.instruction(source);
    let u = w.consume(&a, &inst, "S", t).unwrap();
    w.record_paper_acceptance(&u, "AS", t).unwrap();
    let one = [f];
    let (sp, lin): (&[PairFill], &[PairFill]) = if linear { (&one, &[]) } else { (&[], &one) };
    let x = w.monitor(&a, sp, lin, Some(mark(n)), n).unwrap();
    let q = HedgeRequest {
        review_sequence: x.sequence,
        role: target,
        signed_quantity: qty,
        limit_ticks: ticks,
        expires_ns: n + SEC,
        spot: mark(n),
        linear_id: r.package.change.instrument_id.clone(),
        linear_ticks: 9_100_000,
        linear_at_ns: n,
    };
    let h = w.approve_hedge(&a, &q, n).unwrap();
    let used = w.consume_hedge(&h, &q, "once", n + 1).unwrap();
    let half = qty.unsigned_abs() / 2;
    let g = PairFill {
        order_id: 8,
        match_id: 1,
        qty: half,
        ticks,
        leaves: half,
        timestamp_ns: n + 3,
        taker: true,
    };
    let fills = &[
        g,
        PairFill {
            match_id: 2,
            leaves: 0,
            timestamp_ns: n + 4,
            ..g
        },
    ][..count];
    if count > 0 {
        w.record_hedge(
            &used,
            HedgeAck {
                order_id: 8,
                reference: "a".repeat(64),
            },
            n + 2,
        )
        .unwrap();
        w.monitor_all(&a, [sp, lin, fills], Some(mark(n + 5)), n + 5)
            .unwrap();
    }
    let mut ends = end_pair(n + 6);
    ends[0].cancelled = f.leaves;
    if !linear {
        ends.swap(0, 1)
    }
    let pair = w.reconcile_terminal(&a, ends, n + 6).unwrap();
    let (kind, order_id, at_ns, cancelled) = match count {
        0 => (EndKind::Rejected, 0, 0, 0),
        1 => (EndKind::Cancelled, 8, n + 4, half),
        _ => (EndKind::Filled, 8, n + 4, 0),
    };
    let end = LegEnd {
        kind,
        use_sequence: used.sequence,
        order_id,
        cancelled,
        at_ns,
        digest: [3; 32],
    };
    let market = |role| {
        if role == Role::Spot {
            Market::Spot(Btc, c.opening.universe.spot[&Btc])
        } else {
            Market::Linear(c.opening.universe.linear[&q.linear_id].clone())
        }
    };
    let sequence = pair.exposure.sequence;
    let scope = r.package.scope;
    let a = data(
        OrderCut {
            scope: scope.clone(),
            market: market(source),
            approval_id: pair.exposure.approval_id,
            sequence,
            signed_quantity: inst.signed_quantity,
            end: ends[usize::from(!linear)],
        },
        &one,
        -D,
    );
    let b = data(
        OrderCut {
            scope,
            market: market(target),
            approval_id: used.approval_id,
            sequence: sequence + 1,
            signed_quantity: qty,
            end,
        },
        fills,
        if count == 0 { 0 } else { C },
    );
    assert!(matches!(w.hedged_fees(t, ev(&a), ev(&b)), Err(E::NotFinal)));
    w.reconcile_hedge(&used, end, n + 7).unwrap();
    (c, w, t, a, b)
}

#[test]
fn both_directions() {
    let _guard = SERIAL.lock().unwrap();
    for role in [Role::Linear, Role::Spot] {
        for count in 0..=2 {
            let l = Lab::new();
            let (c, w, t, a, mut b) = history(&l, role, count);
            let saved = l.bytes();
            let before = w.snapshot(t).unwrap().balances;
            assert!(before.active.as_ref().unwrap().frozen);
            let r = w.hedged_fees(t, ev(&a), ev(&b)).unwrap();
            let credit = if count > 0 { C } else { 0 };
            assert_eq!(
                (r.debit, r.credit, r.net),
                (D as u128, credit as u128, credit - D)
            );
            let price = if role == Role::Linear { 364 } else { 360 };
            assert_eq!(r.original.notional, (724 - price) * USD);
            assert_eq!(r.hedge.notional, price * USD / 2 * count as u128);
            assert_eq!(r.hedge.rows().len(), count);
            b.0.rows.reverse();
            b.0.rows.extend_from_within(..);
            b.1.rows.extend_from_within(..);
            assert_eq!(w.snapshot(t).unwrap().balances, before);
            drop(w);
            let replay = |b: &Data, pin: &[u8]| {
                c.replay_hedged_fees(&l.primary.0, t + 1, ev(&a), ev(b), pin)
            };
            let pin = r.checkpoint();
            assert_eq!(replay(&b, pin).unwrap(), r);
            assert!(matches!(replay(&b, &pin[1..]), Err(E::Checkpoint)));
            if count > 0 {
                for m in &mut b.1.rows {
                    m.id += 1000
                }
                assert!(matches!(replay(&b, pin), Err(E::Checkpoint)));
            }
            assert_eq!(saved, l.bytes());
        }
    }
    println!("PASS hedged fees both directions USD18 net=-36400000000000001 unchanged journals");
}

#[test]
fn reject_inconsistent_orders() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (_, w, t, a, b) = history(&l, Role::Linear, 2);
    let saved = l.bytes();
    let mut x;
    macro_rules! bad{($e:ident,$($change:expr),+)=>{{
x=b.clone();
$($change;)+
assert!(matches!(w.hedged_fees(t,ev(&a),ev(&x)),Err(E::$e)));
}}}
    bad!(
        Identity,
        x.0.rows[0].id = a.0.rows[0].id,
        x.1.rows[0].fee_id = a.0.rows[0].id
    );
    bad!(Identity, x.1.rows[0].id = a.1.rows[0].id);
    bad!(Coverage, x.0.rows.pop(), x.1.rows.pop());
    bad!(
        Conflict,
        x.0.rows.push(Fee {
            atoms: 1,
            ..x.0.rows[1]
        })
    );
    bad!(Mismatch, x.0.rows[0].fill.order_id = 7);
    bad!(Mismatch, x.1.rows[0].atoms += 1);
    bad!(Totals, x.0.credit += 1);
    bad!(Binding, x.1.source = 11);
    bad!(
        Binding,
        x.0.cut.end.digest = [9; 32],
        x.1.cut = x.0.cut.clone()
    );
    bad!(
        Binding,
        x.0.cut.market = a.0.cut.market.clone(),
        x.1.cut = x.0.cut.clone()
    );
    bad!(
        Binding,
        x.0.cut.signed_quantity *= 2,
        x.1.cut = x.0.cut.clone()
    );
    bad!(Binding, x.0.cut.sequence -= 1, x.1.cut = x.0.cut.clone());
    assert!(matches!(w.hedged_fees(t, ev(&b), ev(&a)), Err(E::Binding)));
    let extreme = |x: &Data, n| {
        data(
            x.0.cut.clone(),
            &x.0.rows.iter().map(|r| r.fill).collect::<Vec<_>>(),
            n,
        )
    };
    for (v, z) in [(i128::MIN, i128::MIN), (i128::MIN, -1), (i128::MAX, 1)] {
        assert!(matches!(
            w.hedged_fees(t, ev(&extreme(&a, v)), ev(&extreme(&b, z))),
            Err(E::Overflow)
        ));
    }
    assert_eq!(saved, l.bytes());
}

#[test]
fn restart() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (c, w, t, a, b) = history(&l, Role::Linear, 2);
    let r = w.hedged_fees(t, ev(&a), ev(&b)).unwrap();
    drop(w);
    if let Some(path) = env::var_os("RISKRT_R11H1_READ") {
        let cp = Checkpoint::new(env::var_os("RISKRT_R11H1_COPY").unwrap(), 73).unwrap();
        let cfg = completion_cfg(partial_inputs(cp).0);
        let p = Path::new(&path);
        let pin = fs::read(p.with_file_name("hedge.pin")).unwrap();
        assert_eq!(
            cfg.replay_hedged_fees(p, t + 10, ev(&a), ev(&b), &pin)
                .unwrap(),
            r
        );
        return;
    }
    let p = &l.primary.0;
    let saved = l.bytes();
    fs::write(p.with_file_name("hedge.pin"), r.checkpoint()).unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "hedge_fees::restart"])
        .env("RISKRT_R11H1_READ", p)
        .env("RISKRT_R11H1_COPY", &l.archive.0)
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{output:?}"
    );
    assert_eq!(saved, l.bytes());
    for (file, bytes) in [
        p.join("commands.bin"),
        p.join("receipts.bin"),
        l.archive.0.join("checkpoints.bin"),
    ]
    .into_iter()
    .zip(saved)
    {
        let torn = &bytes[..bytes.len() - 1];
        fs::write(&file, torn).unwrap();
        assert!(matches!(
            c.replay_hedged_fees(p, t, ev(&a), ev(&b), r.checkpoint()),
            Err(E::Journal(_))
        ));
        assert_eq!(fs::read(&file).unwrap(), torn);
        fs::write(file, bytes).unwrap();
    }
}

#[test]
fn atomic_fee_registry() {
    use fees::registry::{Claim, Policy, Registry};
    let _guard = SERIAL.lock().unwrap();
    let make = |h, offset: u128, keep_last: bool| {
        let l = Lab::new();
        let (c, w, t, mut a, mut b) = history_for(&l, Role::Linear, 2, h);
        let saved = l.bytes();
        for order in [&mut a, &mut b] {
            for (i, (fee, cash)) in order.0.rows.iter_mut().zip(&mut order.1.rows).enumerate() {
                if i != 1 || !keep_last {
                    fee.id += offset;
                    cash.fee_id = fee.id;
                    cash.id += offset;
                }
            }
        }
        let r = w.hedged_fees(t, ev(&a), ev(&b)).unwrap();
        drop(w);
        let x = Claim::hedged(&c, &l.primary.0, t, ev(&a), ev(&b), r.checkpoint()).unwrap();
        assert_eq!(saved, l.bytes());
        (x, a.0.cut.scope)
    };
    let (first, scope) = make(73, 0, false);
    let p = Policy {
        scope,
        history: 900,
        sources: [11, 22],
        max_rows: 6,
    };
    let (a, b) = (common::Temp::new(), common::Temp::new());
    let files = || [&a.0, &b.0].map(|d| fs::read(d.join("fees.bin")).unwrap());
    let mut book = Registry::create(&a.0, &b.0, p.clone()).unwrap();
    assert!(book.register(&first).unwrap());
    let before = files();
    assert!(matches!(
        book.register(&make(74, 100, true).0),
        Err(E::Identity)
    ));
    assert_eq!(before, files());
    let second = make(74, 100, false).0;
    assert!(book.register(&second).unwrap());
    drop(book);
    let archive = [first, second];
    let mut book = Registry::recover(&a.0, &b.0, p, &archive).unwrap();
    assert!(!book.register(&archive[1]).unwrap());
    assert_eq!(book.totals().unwrap().net, 2 * (C - D));
    println!("PASS atomic hedge registry refused duplicate zero row");
}

#[test]
fn fee_cash() {
    use fees::registry::{Claim, Policy, Registry, cash::*};
    let _guard = SERIAL.lock().unwrap();
    for role in [Role::Spot, Role::Linear] {
        let l = Lab::new();
        let (c, w, t, a, b) = history(&l, role, 2);
        let r = w.hedged_fees(t, ev(&a), ev(&b)).unwrap();
        drop(w);
        let h = [Claim::hedged(&c, &l.primary.0, t, ev(&a), ev(&b), r.checkpoint()).unwrap()];
        let p = Policy {
            history: 900,
            scope: a.0.cut.scope.clone(),
            sources: [11, 22],
            max_rows: 3,
        };
        let (x, y) = (common::Temp::new(), common::Temp::new());
        let mut w = Registry::create(&x.0, &y.0, p.clone()).unwrap();
        w.register(&h[0]).unwrap();
        drop(w);
        let now = t * SEC + 10;
        let cut = Balance {
            scope: p.scope.clone(),
            history: 900,
            sources: p.sources,
            packages: 1,
            version: 1,
            as_of_ns: now,
            opening: USD,
            closing: USD - (D - C) as u128,
        };
        let rows = [&a, &b]
            .into_iter()
            .flat_map(|z| {
                z.1.rows.iter().map(move |&cash| Line {
                    approval: z.1.cut.approval_id,
                    cash,
                })
            })
            .collect();
        let mut s = Statement {
            cut,
            source: 33,
            currency: "USD".into(),
            scale: 18,
            state: State::Settled,
            debit: D as u128,
            credit: C as u128,
            rows,
        };
        let read = |s: &Statement<Line, Balance>| {
            p.reconcile_cash(
                &x.0,
                &y.0,
                &h,
                Anchor {
                    source: 33,
                    version: 1,
                    opening: USD,
                    max_age_ns: 1,
                },
                s,
                now,
            )
        };
        assert_eq!(read(&s).unwrap().lines(), s.rows);
        let key = a.0.cut.approval_id;
        assert_eq!(h[0].settlement(key, &s.rows, 0).unwrap(), C - D);
        assert!(h[0].settlement(key, &s.rows[..2], 0).is_err());
        assert!(h[0].settlement(key, &s.rows, now).is_err());
        s.rows[2].approval = s.rows[0].approval;
        assert!(matches!(read(&s), Err(E::Mismatch)));
    }
    println!("PASS hedge cash both directions including zero");
}

#![cfg(unix)]
#[path = "support/checkpoints.rs"]
mod common;
#[path = "support/paper.rs"]
mod fixture;
#[path = "support/packages.rs"]
mod seed;
use riskrt_crypto::{
    Asset::Btc,
    USD_ATOMS_PER_CENT as C,
    ledger::durable::{
        HaltReason,
        paper::{portfolio::*, *},
    },
    *,
};
use std::fs;

fn setup() -> (fixture::Scenario, Evidence, Buy) {
    let mut f = fixture::scenario();
    let g = &mut f.genesis;
    g.ledger.cash_usd_atoms = 1000 * C;
    let o = &mut f.command.intent.order;
    o.lots = 10000;
    o.limit_ticks = 9000000;
    o.max_fee_usd_atoms = 9 * C;
    let u = o.units;
    let m = MarketMark {
        units: u,
        ticks: 9000000,
        observed_at: 1000,
    };
    f.command.market.marks.insert(Btc, m);
    f.fill.lots = 4000;
    f.fill.fill_ticks = m.ticks;
    f.fill.quote_usd_atoms = 360 * C;
    f.fill.fee_usd_atoms = 0;
    assert_eq!(f.terminal.client_order_id, o.client_order_id);
    let e = Evidence {
        cut: Cut {
            scope: g.ledger.scope.clone(),
            policy: 1,
            ledger: 1,
            journal: 1,
            market: 2,
            account_source: 10,
            mark_source: 20,
        },
        complete: true,
        observed: 1002,
        cash: 1000 * C,
        held: 0,
        open: vec![],
        outside: None,
        rows: vec![Row {
            asset: Btc,
            symbol: "BTC-USD".into(),
            units: u,
            settled: 0,
            held: 0,
            mark: m,
        }],
    };
    (
        f,
        e,
        Buy {
            id: "next".into(),
            asset: Btc,
            units: u,
            lots: 10000,
            limit_ticks: 9000000,
        },
    )
}

#[test]
fn missing_conflicting_or_unsupported() {
    let (f, e, b) = setup();
    let path = common::Temp::new();
    let p = PaperCoordinator::create(&path.0, f.genesis).unwrap();
    let before = fs::read(&path.0).unwrap();
    let check = |x: &Evidence| p.portfolio_impact(&x.cut, x, &b, 1002);
    let changes: [fn(&mut Evidence); 18] = [
        |x| x.complete = false,
        |x| x.rows.clear(),
        |x| x.rows.push(x.rows[0].clone()),
        |x| x.cash -= 1,
        |x| x.held = 1,
        |x| x.rows[0].settled = 1,
        |x| x.rows[0].held = 1,
        |x| x.cut.scope.venue.push('x'),
        |x| x.cut.scope.account_id.push('x'),
        |x| x.cut.scope.environment = LedgerEnvironment::Live,
        |x| x.cut.policy += 1,
        |x| x.cut.ledger += 1,
        |x| x.cut.journal += 1,
        |x| x.cut.market = 0,
        |x| x.cut.mark_source = 10,
        |x| x.rows[0].symbol.clear(),
        |x| x.rows[0].mark.units.price_scale = 3,
        |x| x.rows[0].units.quantity_scale = 7,
    ];
    for edit in changes {
        let mut x = e.clone();
        edit(&mut x);
        assert!(check(&x).is_err(), "{x:?}")
    }
    let mut x = e.clone();
    x.cut.mark_source = 30;
    assert_eq!(
        p.portfolio_impact(&e.cut, &x, &b, 1002),
        Err(Block::Binding)
    );
    x.rows[0].mark.observed_at = 1003;
    assert_eq!(check(&x), Err(Block::Mark(Btc, Reject::FutureEvidence)));
    for other in [Outside::Derivative, Outside::Collateral] {
        let mut x = e.clone();
        x.outside = Some(other.clone());
        assert_eq!(check(&x), Err(Block::Unsupported(other)));
    }
    assert_eq!(before, fs::read(&path.0).unwrap());
}

#[test]
fn independent_mark_and_checked_amounts() {
    let (f, mut e, mut b) = setup();
    let path = common::Temp::new();
    let p = PaperCoordinator::create(&path.0, f.genesis).unwrap();
    e.rows[0].mark.ticks += 1;
    let r = p.portfolio_impact(&e.cut, &e, &b, 1002).unwrap();
    assert_eq!(
        (r.gross.projected.used_cents, r.required_atoms),
        (901, 910 * C)
    );
    b.lots = u64::MAX;
    b.limit_ticks = u64::MAX;
    assert_eq!(
        p.portfolio_impact(&e.cut, &e, &b, 1002),
        Err(Block::Invalid(Reject::ArithmeticOverflow))
    );
}

#[test]
fn held_partial_uncertain_and_recovered() {
    let (f, mut e, b) = setup();
    let path = common::Temp::new();
    let mut p = PaperCoordinator::create(&path.0, f.genesis).unwrap();
    let a = p.admit(f.command).unwrap();
    e.cut.ledger = 2;
    e.cut.journal = 2;
    e.held = 909 * C;
    e.open.push(Commitment {
        order: a.intent.order.clone(),
        state: State::Reserved,
        progress: OrderProgress {
            hold: a.reservation.hold,
            ..Default::default()
        },
    });
    let review = |p: &PaperCoordinator, x: &Evidence| p.portfolio_impact(&x.cut, x, &b, 1002);
    let r = review(&p, &e).unwrap();
    assert_eq!(r.status.ledger.available_usd_atoms, 91 * C);
    assert_eq!(
        r.restrictions,
        [Reject::UnreconciledOrBusy, Reject::InsufficientUsd]
    );
    assert_eq!(r.free_after_atoms, None);
    let mut bad = e.clone();
    bad.open.push(e.open[0].clone());
    assert_eq!(review(&p, &bad), Err(Block::Commitments));
    bad.open.clear();
    assert_eq!(review(&p, &bad), Err(Block::Commitments));
    p.consume(a.intent, 1001).unwrap();
    assert_eq!(review(&p, &e), Err(Block::Binding));
    e.cut.journal = 3;
    e.open[0].state = State::Uncertain;
    assert_eq!(
        review(&p, &e).unwrap().status.ledger.held_usd_atoms,
        909 * C
    );
    let fill = p.apply_fill(f.fill).unwrap();
    e.cut.journal = 4;
    e.cut.ledger = 3;
    e.cash = 640 * C;
    e.held = 549 * C;
    e.rows[0].settled = 4000;
    e.open[0].state = State::Working;
    e.open[0].progress = fill.progress;
    let g = review(&p, &e).unwrap().gross;
    assert_eq!(
        (
            g.settled.used_cents,
            g.committed.used_cents,
            g.projected.used_cents
        ),
        (360, 900, 1800)
    );
    p.require_reconciliation(HaltReason::FillRejected).unwrap();
    e.cut.journal = 5;
    e.open[0].state = State::Uncertain;
    let bytes = fs::read(&path.0).unwrap();
    let state = p.status().unwrap();
    let approval = p.approval("approval-1").unwrap().unwrap();
    let r = review(&p, &e).unwrap();
    assert_eq!(r.status, state);
    assert_eq!(r.status.ledger.available_usd_atoms, 91 * C);
    assert!(r.restrictions.contains(&Reject::UnreconciledOrBusy));
    drop(p);
    let p = PaperCoordinator::recover(&path.0, &e.cut.scope).unwrap();
    assert_eq!(r, review(&p, &e).unwrap());
    assert_eq!(Some(approval), p.approval("approval-1").unwrap());
    assert_eq!(state, p.status().unwrap());
    assert_eq!(bytes, fs::read(&path.0).unwrap());
}

#[test]
fn isolated_pair_retains_its_hold() {
    use riskrt_crypto::collateral::durable::packages::Role;
    let l = common::Lab::new();
    let (c, q, t, _) = seed::fixture(l.cp.clone());
    let mut w = c.create(&l.primary.0).unwrap();
    let a = w.issue(&q, t).unwrap().approval;
    w.consume(&a, &a.instruction(Role::Spot), "attempt", t)
        .unwrap();
    let bytes = l.bytes();
    let x = Paired::read(&w, t).unwrap();
    assert!(x.pending && x.balances.active.is_some());
    let (f, mut e, b) = setup();
    let path = common::Temp::new();
    let p = PaperCoordinator::create(&path.0, f.genesis).unwrap();
    e.outside = Some(Outside::Paired(Box::new(x)));
    assert_eq!(
        p.portfolio_impact(&e.cut, &e, &b, 1002),
        Err(Block::Unsupported(e.outside.unwrap()))
    );
    assert_eq!(l.bytes(), bytes);
}

use crate::{common::Lab, seed};
use riskrt_crypto::{
    collateral::durable::{
        Checkpoint,
        packages::{fees::*, *},
    },
    funding::State,
};
pub(crate) const T: u64 = 1000;
pub(crate) const N: u64 = T * 1_000_000_000;
pub(crate) const D: i128 = 45_500_000_000_000_001;
pub(crate) const C: i128 = 9_100_000_000_000_000;
pub(crate) type Inputs = (Statement<Fee>, Statement<Cash>);
pub(crate) fn data(cp: Checkpoint) -> (Config, Request, Inputs) {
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
pub(crate) fn evidence(x: &Inputs) -> Evidence<'_> {
    Evidence {
        sources: [11, 22],
        fees: &x.0,
        cash: &x.1,
    }
}
pub(crate) fn setup(l: &Lab) -> (Config, Issuer, Inputs) {
    setup_at(l, 73)
}
pub(crate) fn setup_at(l: &Lab, h: u128) -> (Config, Issuer, Inputs) {
    let (c, mut r, mut x) = data(Checkpoint::new(&l.archive.0, h).unwrap());
    r.history = h;
    x.0.cut.approval_id.0 = h;
    x.1.cut = x.0.cut.clone();
    build(l, c, r, x)
}
pub(crate) fn build(l: &Lab, c: Config, r: Request, x: Inputs) -> (Config, Issuer, Inputs) {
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

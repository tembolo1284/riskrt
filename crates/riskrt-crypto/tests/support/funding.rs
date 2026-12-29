use riskrt_crypto::{
    Asset, LedgerEnvironment, LedgerScope, LinearContractKind, LinearContractSpec,
    LinearInstrumentId, Units, funding::*,
};

pub type Case = (Cut, Statement<Payment>, Statement<Movement>);

pub fn sample() -> Case {
    let w = Window {
        scope: LedgerScope {
            environment: LedgerEnvironment::Paper,
            venue: "paper".into(),
            account_id: "a1".into(),
            portfolio_id: "p1".into(),
        },
        contract: LinearContractSpec {
            instrument_id: LinearInstrumentId::new("paper", "BTC-PERP"),
            kind: LinearContractKind::Perpetual,
            asset: Asset::Btc,
            units: Units {
                quantity_atoms: 1,
                quantity_scale: 3,
                price_atoms: 1,
                price_scale: 2,
            },
        },
        after: 172800,
        through: 259200,
        interval: 28800,
    };
    let cut = Cut {
        window: w.clone(),
        funding_source: 11,
        cash_source: 22,
    };
    let pay = |id: &str, start, end, usd_atoms| Payment {
        id: id.into(),
        start,
        end,
        usd_atoms,
    };
    let funding = Statement {
        window: w.clone(),
        state: State::Settled,
        source: 11,
        currency: "USD".into(),
        scale: 18,
        debit: 12500000000000001,
        credit: 8750000000000000,
        rows: vec![
            pay("f1", 172800, 201600, -12500000000000001),
            pay("f2", 201600, 230400, 8750000000000000),
            pay("f3", 230400, 259200, 0),
        ],
    };
    let movement = |id: &str, payment| Movement {
        id: id.into(),
        payment,
    };
    let cash = Statement {
        window: w,
        state: State::Settled,
        source: 22,
        currency: "USD".into(),
        scale: 18,
        debit: 12500000000000001,
        credit: 8750000000000000,
        rows: vec![
            movement("m3", pay("f3", 230400, 259200, 0)),
            movement("m1", pay("f1", 172800, 201600, -12500000000000001)),
            movement("m2", pay("f2", 201600, 230400, 8750000000000000)),
        ],
    };
    (cut, funding, cash)
}

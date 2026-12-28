use super::{BALANCES_SCHEMA, Case, Digest, HASH, MARKS_SCHEMA, Sha256, json, seal};
use riskrt_crypto::{
    Asset::{Btc, Eth, Sol},
    ledger::durable::{
        LedgerGenesis,
        paper::{portfolio::*, *},
    },
    *,
};
use riskrt_pauli::desk::{UNITS, reconcile::*};
use std::{
    collections::BTreeMap as Map,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const T: u64 = 1798300800;
const C: u128 = USD_ATOMS_PER_CENT;
struct Path(PathBuf);
impl Drop for Path {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap()
    }
}
struct Lab {
    book: PaperCoordinator,
    path: Path,
    src: Case,
    e: Evidence,
    b: Buy,
    p: Pin,
}
fn bytes(c: &Case) -> (Vec<u8>, Vec<u8>) {
    let mut w = seal(BALANCES_SCHEMA, &c.balances);
    let mut m = seal(MARKS_SCHEMA, &c.marks);
    w.push(b'\n');
    m.push(b'\n');
    (w, m)
}
fn lab() -> Lab {
    static N: AtomicUsize = AtomicUsize::new(0);
    let file = std::env::temp_dir().join(format!(
        "rr-wallet-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let mut src = Case::fixture();
    let w = &mut src.balances;
    w["inactive_accounts"] = json!(0);
    w["zero_balance_accounts"] = json!(0);
    w["accounts_observed"] = json!(3);
    w["cash"][0]["available"] = json!("1275.75");
    w["cash"][0]["held"] = json!("0");
    w["positions"][1]["available"] = json!("0.3");
    w["positions"][1]["held"] = json!("0");
    src.add_wallet("SOL", "0.01", "0.01", "0");
    src.marks["marks"][1]["ask"] = json!("4000.05");
    let scope = LedgerScope {
        environment: LedgerEnvironment::Paper,
        venue: "coinbase-spot".into(),
        account_id: "fixture".into(),
        portfolio_id: "00000000-0000-4000-8000-000000000001".into(),
    };
    let cut = Cut {
        scope: scope.clone(),
        policy: 1,
        ledger: 1,
        journal: 1,
        market: 2,
        account_source: 10,
        mark_source: 20,
    };
    let eth = Units {
        quantity_scale: 6,
        quantity_atoms: 2,
        price_atoms: 5,
        price_scale: 2,
    };
    let products = Map::from([(Btc, UNITS), (Eth, eth), (Sol, UNITS)]);
    let balances = Map::from([(Btc, 1500000), (Eth, 300000), (Sol, 1000000)]);
    let rows = [(Btc, 10000001, T), (Eth, 80001, T), (Sol, 20001, T + 1)]
        .map(|(asset, ticks, observed_at)| {
            let units = products[&asset];
            Row {
                asset,
                symbol: asset.product().into(),
                units,
                settled: balances[&asset],
                held: 0,
                mark: MarketMark {
                    units,
                    ticks,
                    observed_at,
                },
            }
        })
        .to_vec();
    let cash = 127575 * C;
    let policy = Policy {
        version: 1,
        enabled: true,
        portfolio_id: scope.portfolio_id.clone(),
        max_age_seconds: 10,
        max_price_deviation_bps: 100,
        fee_buffer_bps: 100,
        max_gross_position_cents: 300000,
        products: products
            .iter()
            .map(|(&a, &units)| {
                (
                    a,
                    ProductLimits {
                        units,
                        max_order_lots: 100000,
                        max_order_cents: 10000,
                        max_position_cents: 200000,
                    },
                )
            })
            .collect(),
    };
    let ledger = LedgerGenesis {
        scope,
        cash_usd_atoms: cash,
        products,
        balances,
        history_capacity: 32,
    };
    let book = PaperCoordinator::create(&file, PaperGenesis { policy, ledger }).unwrap();
    let e = Evidence {
        cut: cut.clone(),
        observed: T,
        complete: true,
        cash,
        held: 0,
        rows,
        open: vec![],
        outside: None,
    };
    let b = Buy {
        id: "next".into(),
        asset: Btc,
        units: UNITS,
        lots: 10000,
        limit_ticks: 10000000,
    };
    let (w, m) = bytes(&src);
    let p = Pin {
        cut,
        usd: "0768c15f6db4621a0bce9eedec5bc7e6db69343c992d95d3522e0fac72c9e148".into(),
        assets: Map::from([
            (
                Btc,
                "3e550937744120857deb310e054e0149c78276d45705dd33070330fbce4037dc".into(),
            ),
            (
                Eth,
                "ca039912ad61b0495fb3940cfc83131dfdbf71b89faaf25765d7c5378abf54cd".into(),
            ),
            (Sol, HASH.into()),
        ]),
        wallet_sha256: Sha256::digest(w).into(),
        marks_sha256: Sha256::digest(m).into(),
    };
    Lab {
        book,
        path: Path(file),
        src,
        e,
        b,
        p,
    }
}
impl Lab {
    fn check(&self, t: u64) -> Result<Review, Error> {
        let (w, m) = bytes(&self.src);
        review(&self.book, &self.p, &self.e, &self.b, &w, &m, t)
    }
    fn repin(&mut self) {
        let (w, m) = bytes(&self.src);
        self.p.wallet_sha256 = Sha256::digest(w).into();
        self.p.marks_sha256 = Sha256::digest(m).into();
    }
}

#[test]
fn exact_three_assets_and_recovery() {
    let mut x = lab();
    let before = fs::read(&x.path.0).unwrap();
    let r = x.check(T + 2).unwrap();
    assert_eq!(r.identity, x.p);
    assert_eq!(r.risk.gross.settled.used_cents, 270204);
    assert_eq!(r.risk.gross.projected.used_cents, 271204);
    assert_eq!(r.risk.assets[&Eth].committed_lots, 150000);
    assert!(r.risk.restrictions.is_empty());
    assert_eq!(r.risk.expires, T + 11);
    x.e.rows.reverse();
    drop(x.book);
    x.book = PaperCoordinator::recover(&x.path.0, &x.e.cut.scope).unwrap();
    assert_eq!(x.check(T + 2).unwrap(), r);
    assert_eq!(fs::read(&x.path.0).unwrap(), before);
    assert!(x.check(T + 10).is_ok());
    assert_eq!(
        x.check(T + 11),
        Err(Error::Risk(Block::Invalid(Reject::StaleEvidence)))
    );
    assert_eq!(x.check(T + 1), Err(Error::Clock));
    assert_eq!(x.check(u64::MAX), Err(Error::Clock));
}

#[test]
fn pinned_bytes_and_independent_ledger() {
    let mut x = lab();
    let (w, m) = bytes(&x.src);
    let duplicate =
        String::from_utf8(w)
            .unwrap()
            .replacen("\"cash\":", "\"cash\": [], \"cash\":", 1);
    x.p.wallet_sha256 = Sha256::digest(&duplicate).into();
    assert_eq!(
        review(&x.book, &x.p, &x.e, &x.b, duplicate.as_bytes(), &m, T + 2),
        Err(Error::File)
    );
    x.repin();
    x.src.balances["cash"][0]["available"] = json!("1275.750000000000000001");
    x.src.balances["cash"][0]["total"] = json!("1275.750000000000000001");
    assert_eq!(x.check(T + 2), Err(Error::File));
    x.repin();
    assert_eq!(x.check(T + 2), Err(Error::Amount));
    x.e.cash += 1;
    assert_eq!(x.check(T + 2), Err(Error::Risk(Block::Resources)));
}

#[test]
fn resealed_conflicts_fail_closed() {
    type Edit = fn(&mut Lab);
    let cases: [(Edit, Error); 22] = [
        (|x| x.src = Case::fixture(), Error::Coverage),
        (
            |x| {
                x.src.balances["zero_balance_accounts"] = json!(1);
                x.src.count_one_more()
            },
            Error::Coverage,
        ),
        (
            |x| {
                x.src.balances["inactive_accounts"] = json!(1);
                x.src.count_one_more()
            },
            Error::Coverage,
        ),
        (
            |x| {
                x.p.usd = HASH.into();
                x.src.balances["cash"][0]["account_hash"] = json!(HASH)
            },
            Error::Coverage,
        ),
        (
            |x| {
                x.src.balances["positions"][0]["total"] = json!("0.015000001");
                x.src.balances["positions"][0]["available"] = json!("0.015000001")
            },
            Error::Amount,
        ),
        (
            |x| x.src.marks["unavailable"] = json!([{"product":"ADA-USD","reason":"absent"}]),
            Error::Coverage,
        ),
        (|x| x.src.add_unreadable("LINK"), Error::Coverage),
        (|x| x.src.add_wallet("ADA", "1", "1", "0"), Error::Coverage),
        (
            |x| x.src.balances["environment"] = json!("live"),
            Error::Scope,
        ),
        (|x| x.src.marks["environment"] = json!("live"), Error::Scope),
        (
            |x| x.src.balances["portfolio_hash"] = json!(HASH),
            Error::Scope,
        ),
        (|x| x.p.usd = HASH.into(), Error::Scope),
        (
            |x| x.src.balances["positions"][0]["account_hash"] = json!(HASH),
            Error::Scope,
        ),
        (
            |x| x.src.balances["positions"][1]["currency"] = json!("BTC"),
            Error::Coverage,
        ),
        (
            |x| x.src.marks["marks"][1]["ask"] = json!("4000.051"),
            Error::Price,
        ),
        (
            |x| x.src.marks["marks"][1]["venue_time_ms"] = json!(T * 1000 + 1041),
            Error::Clock,
        ),
        (
            |x| x.src.marks["observed_end_ms"] = json!(T * 1000 + 1100),
            Error::Clock,
        ),
        (|x| x.e.rows[0].mark.observed_at += 1, Error::Clock),
        (|x| x.e.rows[2].settled -= 1, Error::Amount),
        (|x| x.e.cut.journal += 1, Error::Scope),
        (|x| x.e.complete = false, Error::Risk(Block::Binding)),
        (
            |x| x.e.outside = Some(Outside::Collateral),
            Error::Risk(Block::Unsupported(Outside::Collateral)),
        ),
    ];
    for (i, (edit, expected)) in cases.into_iter().enumerate() {
        let mut x = lab();
        let before = fs::read(&x.path.0).unwrap();
        edit(&mut x);
        x.repin();
        assert_eq!(x.check(T + 2), Err(expected), "case {i}");
        assert_eq!(fs::read(&x.path.0).unwrap(), before);
    }
}

#[test]
fn uncertain_order_keeps_the_full_hold() {
    let mut x = lab();
    let order = LedgerOrder {
        scope: x.e.cut.scope.clone(),
        approval_id: "approval".into(),
        client_order_id: "order".into(),
        fingerprint: HASH.into(),
        asset: Btc,
        side: Side::Buy,
        units: UNITS,
        lots: 10000,
        limit_ticks: 10000000,
        max_fee_usd_atoms: 10 * C,
    };
    let intent = PaperIntent {
        order: order.clone(),
        proposal_id: "prior".into(),
        leg_id: "spot".into(),
        requested_expires_at: T + 5,
    };
    let market = MarketEvidence {
        venue: order.scope.venue.clone(),
        sequence: 1,
        complete: true,
        marks: x
            .e
            .rows
            .iter()
            .map(|r| {
                (
                    r.asset,
                    MarketMark {
                        observed_at: T - 1,
                        ticks: if r.asset == Btc {
                            10000000
                        } else {
                            r.mark.ticks
                        },
                        units: r.units,
                    },
                )
            })
            .collect(),
    };
    let a = x
        .book
        .admit(AdmissionCommand {
            intent: intent.clone(),
            market,
            now: T - 1,
        })
        .unwrap();
    x.book.consume(intent, T).unwrap();
    x.e.cut.journal = 3;
    x.e.cut.ledger = 2;
    x.p.cut = x.e.cut.clone();
    x.e.held = 1010 * C;
    x.src.balances["cash"][0]["held"] = json!("10.10");
    x.src.balances["cash"][0]["available"] = json!("1265.65");
    x.repin();
    assert_eq!(x.check(T + 2), Err(Error::Risk(Block::Commitments)));
    x.e.open.push(Commitment {
        order,
        state: State::Uncertain,
        progress: OrderProgress {
            hold: a.reservation.hold,
            ..Default::default()
        },
    });
    let before = fs::read(&x.path.0).unwrap();
    let r = x.check(T + 2).unwrap();
    assert!(r.risk.restrictions.contains(&Reject::UnreconciledOrBusy));
    assert_eq!(r.risk.status.ledger.held_usd_atoms, 1010 * C);
    assert_eq!(fs::read(&x.path.0).unwrap(), before);
}

//! Offline, independent synthetic balances and marks. Accepts no venue inputs.
use riskrt_crypto::{
    Asset::*,
    ledger::durable::{
        LedgerGenesis,
        paper::{portfolio::*, *},
    },
    *,
};
use riskrt_planck::dirac::{DiracError, impact::*};
use std::{env, fs};
const NOW: u64 = 1_704_067_201;
const REPLAY: u64 = 1_704_067_201_001_000_000;
const DAY: &str = include_str!("../../../../dirac/fixtures/gate1/day-sequence-2.json");

fn demo() {
    let path = env::temp_dir().join(format!("rr11-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let scope = LedgerScope {
        environment: LedgerEnvironment::Paper,
        venue: "planck:lab".into(),
        account_id: "paper-account-001".into(),
        portfolio_id: "paper-portfolio-001".into(),
    };
    let pin = Cut {
        scope: scope.clone(),
        policy: 1,
        ledger: 1,
        journal: 1,
        market: 1,
        account_source: 10,
        mark_source: 20,
    };
    let u = Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    };
    let limits = ProductLimits {
        units: u,
        max_order_lots: 10000,
        max_order_cents: 900,
        max_position_cents: 2000,
    };
    let keys = [Btc, Eth, Sol];
    let policy = Policy {
        enabled: true,
        version: 1,
        portfolio_id: scope.portfolio_id.clone(),
        max_age_seconds: 60,
        max_price_deviation_bps: 100,
        fee_buffer_bps: 100,
        max_gross_position_cents: 2000,
        products: keys.map(|a| (a, limits)).into(),
    };
    for (eth, age) in [(300000u128, 60), (300500, 0), (300000, 61)] {
        let file = path.join(format!("{eth}-{age}"));
        let ledger = LedgerGenesis {
            scope: scope.clone(),
            cash_usd_atoms: 10 * USD_ATOMS_PER_DOLLAR,
            products: keys.map(|a| (a, u)).into(),
            balances: [(Btc, 0), (Eth, eth), (Sol, 5000000)].into(),
            history_capacity: 8,
        };
        let paper = PaperCoordinator::create(
            &file,
            PaperGenesis {
                ledger,
                policy: policy.clone(),
            },
        )
        .unwrap();
        let bytes = fs::read(&file).unwrap();
        let before = paper.status().unwrap();
        let mut e = Evidence {
            cut: pin.clone(),
            complete: true,
            observed: NOW,
            cash: 1000 * USD_ATOMS_PER_CENT,
            held: 0,
            open: vec![],
            outside: None,
            rows: [(Btc, 0, 9000000), (Eth, eth, 200000), (Sol, 5000000, 10000)]
                .map(|(asset, settled, ticks)| Row {
                    asset,
                    symbol: asset.product().into(),
                    units: u,
                    settled,
                    held: 0,
                    mark: MarketMark {
                        units: u,
                        ticks,
                        observed_at: if asset == Sol { NOW - age } else { NOW },
                    },
                })
                .into(),
        };
        let review = |e: &Evidence, t| day_impact(&paper, &pin, e, DAY, "paper-run-001", t, NOW);
        assert!(matches!(
            review(&e, REPLAY + 5_000_000_000),
            Err(Failure::Proposal(DiracError::ReplayExpired))
        ));
        if age == 61 {
            assert!(matches!(
                review(&e, REPLAY),
                Err(Failure::Portfolio(Block::Mark(Sol, Reject::StaleEvidence)))
            ));
            println!("BLOCKED SOL StaleEvidence");
        } else {
            let r = review(&e, REPLAY).unwrap();
            e.rows.reverse();
            assert_eq!(review(&e, REPLAY).unwrap(), r);
            let g = r.gross;
            let extra = u128::from(eth > 300000);
            assert_eq!(
                (
                    g.settled.used_cents,
                    g.proposal_delta_cents,
                    g.projected.used_cents,
                    g.projected.excess_cents
                ),
                (1100 + extra, 900, 2000 + extra, extra)
            );
            assert_eq!(r.free_after_atoms, Some(91 * USD_ATOMS_PER_CENT));
            assert_eq!(
                r.restrictions,
                if extra == 0 {
                    vec![]
                } else {
                    vec![Reject::GrossPositionLimit]
                }
            );
            assert_eq!(r.expires, if age == 60 { NOW + 1 } else { NOW + 5 });
            println!(
                "gross {} -> {} cents, delta {}, headroom {}, excess {}, fee {}, free {} cents, {:?}",
                g.settled.used_cents,
                g.projected.used_cents,
                g.proposal_delta_cents,
                g.projected.headroom_cents,
                g.projected.excess_cents,
                r.fee_atoms / USD_ATOMS_PER_CENT,
                r.free_after_atoms.unwrap() / USD_ATOMS_PER_CENT,
                r.restrictions
            );
            for (a, x) in &r.assets {
                println!(
                    "{a:?} {} -> {} cents, headroom {}",
                    x.exposure.settled.used_cents,
                    x.exposure.projected.used_cents,
                    x.exposure.projected.headroom_cents
                );
            }
        }
        assert_eq!(before, paper.status().unwrap());
        assert_eq!(before.approval_count, 0);
        assert_eq!(bytes, fs::read(file).unwrap());
    }
    fs::remove_dir_all(path).unwrap();
}
fn main() {
    demo()
}
#[test]
fn native_portfolio() {
    demo()
}

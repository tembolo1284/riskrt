//! Shared Dirac -> riskrt -> Pauli -> Planck laboratory.

#[path = "../fixtures/dirac_shared.rs"]
mod fixture;

#[path = "risk_lab/input.rs"]
mod input;

#[allow(dead_code)]
#[path = "risk_lab/store.rs"]
mod store;

#[path = "risk_lab/evidence.rs"]
mod evidence;

#[path = "dirac_lab/model.rs"]
mod model;

#[path = "dirac_lab/next_order.rs"]
mod next_order;

#[path = "dirac_lab/receipt.rs"]
mod receipt;

#[path = "dirac_lab/scenario.rs"]
mod scenario;

use std::io::{self, Read};
use std::path::Path;

use input::{LabInput, Mode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Explicit fixture production, separate from
    // the risk approval and execution paths.
    if let [command, directory] = args.as_slice()
        && command == "fixture"
    {
        fixture::write_artifacts(Path::new(directory))?;

        println!("Dirac sequence 2 and 7 artifacts generated.");

        println!("No risk approval or order transmitted.");

        return Ok(());
    }

    let mut tokens = String::new();

    io::stdin().take(129).read_to_string(&mut tokens)?;

    let input = LabInput::parse(args, &tokens)?;

    println!("Dirac / riskrt / Pauli / Planck integration");

    match input.mode {
        Mode::Execute => {
            scenario::execute(&input)?;
        }

        Mode::Recover => {
            scenario::recover(&input)?;
        }
    }

    println!("Paper-only experiment complete.");

    println!("No Coinbase order was transmitted.");

    Ok(())
}

#[cfg(test)]
#[test]
fn same_dirac_buy_different_eth_inventory() -> model::LabResult<()> {
    use model::*;
    use pauli_planck::{
        CancelClaims, ClientIds, OrderRegistry, PaperClaims, ReportCheckpoint, ReportJournal,
    };
    use riskrt_crypto::{
        Asset::*,
        Reject,
        ledger::durable::paper::{MarketMark, PaperCoordinator, PaperError},
    };
    use riskrt_planck::{IntegrationError, dirac::*};
    use std::{fs, num::NonZeroU64};
    let p = read_day_proposal(&fixture::day_json(2)?, fixture::RUN_ID, fixture::ACCOUNT_ID)?;
    let role = Role::Maker(&p);
    let now = 1_704_067_201;
    let dir = std::env::temp_dir().join(format!("riskrt-gross-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let scope = role.scope(&dir.join("state"))?;
    for (case, eth, expected) in [
        ("at", 300_000u128, None),
        ("over", 300_500, Some(Reject::GrossPositionLimit)),
        ("stale", 300_000, Some(Reject::StaleEvidence)),
    ] {
        let root = dir.join(case);
        fs::create_dir(&root)?;
        let ids = ClientIds::create(&root.join("ids"), scope.clone(), role.client_id())?;
        let cp = ReportCheckpoint::new(
            scope.clone(),
            role.client_id(),
            NonZeroU64::MIN,
            NonZeroU64::MIN,
        )?;
        let reports = ReportJournal::create(&root.join("reports"), &ids, &cp)?;
        let registry = OrderRegistry::create(&root.join("orders"), &ids, &reports)?;
        let claims = PaperClaims::create(&root.join("claims"), &registry, &reports)?;
        let cancels = CancelClaims::create(&root.join("cancels"), &claims, &registry, &reports)?;
        let mut g = genesis(&scope, role)?;
        let mut m = independent_market(&scope, 1, now)?;
        for (asset, lots, ticks) in [(Eth, eth, 200_000), (Sol, 5_000_000, 10_000)] {
            g.ledger.products.insert(asset, units());
            g.ledger.balances.insert(asset, lots);
            g.policy.products.insert(asset, g.policy.products[&Btc]);
            m.marks.insert(
                asset,
                MarketMark {
                    units: units(),
                    ticks,
                    observed_at: now,
                },
            );
        }
        if case == "stale" {
            m.marks.get_mut(&Sol).unwrap().observed_at -= 61;
        }
        let paper = PaperCoordinator::create(root.join("paper"), g)?;
        let mut s = store::ClientStore {
            ids,
            registry,
            reports,
            claims,
            cancels,
            paper,
        };
        s.register(role)?;
        let before = s.paper.status()?;
        let result = review_registered_day(
            &mut s.paper,
            &s.registry,
            &s.reports,
            &p,
            m,
            ReplayReview {
                expected_scope: &scope,
                wire_client_id: WIRE_ID,
                expected_symbol_id: SYMBOL_ID,
                replay_now_ns: 1_704_067_201_001_000_000,
                wall_now_seconds: now,
                clock: report_clock(),
                max_fee_usd_atoms: MAKER_FEE,
            },
        );
        assert!(!s.claims.is_claimed(WIRE_ID));
        if let Some(reason) = expected {
            assert!(
                matches!(&result,Err(DiracError::Integration(IntegrationError::Paper(PaperError::Risk(r)))) if *r==reason),
                "{result:?}"
            );
            assert_eq!(s.paper.status()?, before);
            assert!(s.paper.approval(&p.approval_id())?.is_none());
        } else {
            assert_eq!(result?.reservation.hold.held_usd_atoms, MAKER_INITIAL_HOLD);
        }
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

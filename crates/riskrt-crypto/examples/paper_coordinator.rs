//! Complete synthetic paper risk and accounting lifecycle.
//!
//! No external exchange execution is performed.

#[path = "../tests/support/paper.rs"]
mod fixture;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use riskrt_crypto::ledger::USD_ATOMS_PER_CENT;

use riskrt_crypto::ledger::durable::paper::{PaperCoordinator, PaperError, inspect_paper};

use riskrt_crypto::Asset;

fn format_usd(atoms: u128) -> String {
    let cents = atoms / USD_ATOMS_PER_CENT;

    format!("${}.{:02}", cents / 100, cents % 100,)
}

fn print_status(paper: &PaperCoordinator) -> Result<(), Box<dyn Error>> {
    let status = paper.status()?;

    println!("  Journal sequence: {}", status.last_sequence,);

    println!("  Accounting version: {}", status.ledger.version,);

    println!("  Risk policy version: {}", status.policy_version,);

    println!("  Market sequence: {}", status.last_market_sequence,);

    println!(
        "  Settled USD: {}",
        format_usd(status.ledger.cash_usd_atoms),
    );

    println!("  Held USD: {}", format_usd(status.ledger.held_usd_atoms),);

    println!(
        "  Available USD: {}",
        format_usd(status.ledger.available_usd_atoms),
    );

    println!(
        "  BTC inventory atoms: {}",
        status.ledger.assets[&Asset::Btc].position_atoms,
    );

    println!("  Historical approvals: {}", status.approval_count,);

    println!("  Active order: {:?}", status.ledger.active_order_id,);

    println!("  Reconciliation halt: {:?}", status.halt_reason,);

    Ok(())
}

fn run(path: &Path) -> Result<(), Box<dyn Error>> {
    let scenario = fixture::scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    println!("riskrt unified paper trading coordinator");

    println!("======================================");

    println!("Journal: {}", path.display());

    let mut paper = PaperCoordinator::create(path, scenario.genesis)?;

    println!("\nOpening portfolio: PASSED");

    print_status(&paper)?;

    let admission = paper.admit(scenario.command.clone())?;

    assert_eq!(paper.last_sequence(), 2);

    println!("\nPre-trade risk and reservation: PASSED");

    println!(
        "  Risk notional: {} cents",
        admission.assessment.conservative_order_cents,
    );

    println!("  Approval expiry: {}", admission.expires_at,);

    print_status(&paper)?;

    drop(paper);

    let mut paper = PaperCoordinator::recover(path, &scope)?;

    let reserved = paper
        .approval("approval-1")?
        .ok_or("missing recovered approval")?;

    assert!(reserved.is_reserved());

    println!("\nCoordinated reservation recovery: PASSED");

    let permit = paper.consume(scenario.command.intent.clone(), 1_001)?;

    assert_eq!(paper.last_sequence(), 3);

    println!("\nSingle-use paper approval consumption: PASSED");

    println!(
        "  Client order ID: {}",
        permit.admission.intent.order.client_order_id,
    );

    drop(paper);

    let mut paper = PaperCoordinator::recover(path, &scope)?;

    assert!(matches!(
        paper.consume(scenario.command.intent.clone(), 1_001,),
        Err(PaperError::AlreadyConsumed),
    ));

    println!("Duplicate consumption after recovery: PASSED");

    let fill_receipt = paper.apply_fill(scenario.fill.clone())?;

    assert_eq!(paper.last_sequence(), 4);

    println!("\nPartial fill accounting: PASSED");

    print_status(&paper)?;

    drop(paper);

    let mut paper = PaperCoordinator::recover(path, &scope)?;

    let duplicate = paper.apply_fill(scenario.fill)?;

    assert_eq!(duplicate, fill_receipt);

    assert_eq!(paper.last_sequence(), 4);

    println!("\nDuplicate fill recovery: PASSED");

    let terminal_receipt = paper.reconcile_terminal(scenario.terminal.clone())?;

    assert_eq!(paper.last_sequence(), 5);

    println!("\nTerminal reconciliation: PASSED");

    print_status(&paper)?;

    drop(paper);

    let mut paper = PaperCoordinator::recover(path, &scope)?;

    let duplicate_terminal = paper.reconcile_terminal(scenario.terminal)?;

    assert_eq!(duplicate_terminal, terminal_receipt,);

    assert_eq!(paper.last_sequence(), 5);

    println!("\nDuplicate terminal recovery: PASSED");

    let mut second = scenario.command;

    second.intent.order.approval_id = "approval-2".to_owned();

    second.intent.order.client_order_id = "order-2".to_owned();

    second.intent.order.fingerprint = "b".repeat(64);

    second.intent.proposal_id = "proposal-2".to_owned();

    second.market.sequence = 2;

    second.now = 1_004;

    for mark in second.market.marks.values_mut() {
        mark.observed_at = second.now;
    }

    paper.admit(second)?;

    assert_eq!(paper.last_sequence(), 6);

    assert_eq!(
        paper.status()?.ledger.available_usd_atoms,
        2_930 * USD_ATOMS_PER_CENT,
    );

    println!("\nSecond portfolio-aware admission: PASSED");

    print_status(&paper)?;

    let final_status = paper.status()?;

    drop(paper);

    assert_eq!(inspect_paper(path)?, final_status,);

    println!("\nRead-only inspection: PASSED");

    let recovered = PaperCoordinator::recover(path, &scope)?;

    assert_eq!(recovered.status()?, final_status,);

    println!("Deterministic coordinated recovery: PASSED");

    println!("\nUnified paper trading lifecycle complete.");

    println!("The second paper reservation remains active.");

    println!("No exchange order was transmitted.");

    Ok(())
}

fn temporary_path() -> Result<PathBuf, Box<dyn Error>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();

    let directory =
        std::env::temp_dir().join(format!("riskrt-paper-{}-{now}", std::process::id(),));

    fs::create_dir(&directory)?;

    Ok(directory.join("paper.riskp"))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let path = match arguments.next() {
        Some(path) => PathBuf::from(path),

        None => temporary_path()?,
    };

    if arguments.next().is_some() {
        return Err("usage: paper_coordinator [journal-path]".into());
    }

    run(&path)
}

//! Demonstrate Pauli registration and report recovery
//! integrated with durable riskrt paper accounting.
//!
//! The reports are synthetic. No sockets are opened,
//! and no exchange orders are transmitted.

#[path = "../fixtures/mod.rs"]
mod fixture;

use std::error::Error;
use std::fs;

use std::path::{Path, PathBuf};

use riskrt_crypto::Asset;

use riskrt_crypto::ledger::USD_ATOMS_PER_CENT;

use riskrt_crypto::ledger::durable::paper::{PaperCoordinator, inspect_paper};

use riskrt_crypto::ledger::durable::paper::bridge::{BridgeCommand, encode_request};

use riskrt_planck::{admit_registered, consume_registered, reconcile_registered};

use fixture::Fixture;

fn format_usd(atoms: u128) -> String {
    let cents = atoms / USD_ATOMS_PER_CENT;

    format!("${}.{:02}", cents / 100, cents % 100,)
}

fn print_status(paper: &PaperCoordinator) -> Result<(), Box<dyn Error>> {
    let status = paper.status()?;

    println!("  Journal sequence: {}", status.last_sequence,);

    println!(
        "  Settled USD: {}",
        format_usd(status.ledger.cash_usd_atoms),
    );

    println!(
        "  Reserved USD: {}",
        format_usd(status.ledger.held_usd_atoms),
    );

    println!(
        "  Available USD: {}",
        format_usd(status.ledger.available_usd_atoms),
    );

    println!(
        "  BTC inventory atoms: {}",
        status.ledger.assets[&Asset::Btc].position_atoms,
    );

    println!("  Active order: {:?}", status.ledger.active_order_id,);

    println!(
        "  Reconciliation required: {}",
        status.ledger.reconciliation_required,
    );

    Ok(())
}

fn run(directory: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir(directory)?;

    let journal = directory.join("paper.riskp");

    let genesis = fixture::genesis();

    let scope = genesis.ledger.scope.clone();

    println!("Pauli Planck -> riskrt paper integration");

    println!("=======================================");

    let mut pauli = Fixture::create(directory)?;

    let mut paper = PaperCoordinator::create(&journal, genesis)?;

    println!("\nPauli durable registration: PASSED");

    println!("  Numeric client ID: {}", pauli.wire_client_id,);

    let admission = admit_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        fixture::correlation(),
        fixture::market(),
        1_000,
    )?;

    println!("\nExact risk admission: PASSED");

    println!("  Fingerprint: {}", admission.intent.order.fingerprint,);

    println!(
        "  Order notional: {} cents",
        admission.assessment.limit_notional_cents,
    );

    print_status(&paper)?;

    consume_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        &admission.intent,
        fixture::clock(),
        1_001,
    )?;

    println!("\nSingle-use risk consumption: PASSED");

    // Controlled synthetic venue observations.
    pauli.accept()?;

    pauli.partial()?;

    let partial = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )?;

    assert_eq!(partial.newly_committed_records, 1,);

    println!("\nPartial fill normalization and accounting: PASSED");

    print_status(&paper)?;

    drop(paper);

    drop(pauli);

    let mut pauli = Fixture::recover(directory)?;

    let mut paper = PaperCoordinator::recover(&journal, &scope)?;

    println!("\nIndependent Pauli and riskrt recovery: PASSED");

    let duplicate = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )?;

    assert_eq!(duplicate.newly_committed_records, 0,);

    assert_eq!(duplicate.status, partial.status,);

    println!("Historical fill replay protection: PASSED");

    pauli.cancel()?;

    let terminal = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )?;

    assert!(terminal.terminal_reconciled);

    assert_eq!(terminal.status.last_sequence, 5,);

    assert_eq!(
        terminal.status.ledger.available_usd_atoms,
        8_000 * USD_ATOMS_PER_CENT,
    );

    assert_eq!(
        terminal.status.ledger.assets[&Asset::Btc].position_atoms,
        40_000,
    );

    println!("\nTerminal reconciliation: PASSED");

    print_status(&paper)?;

    let final_status = paper.status()?;

    drop(paper);

    drop(pauli);

    let pauli = Fixture::recover(directory)?;

    let mut paper = PaperCoordinator::recover(&journal, &scope)?;

    let replay = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )?;

    assert_eq!(replay.newly_committed_records, 0,);

    assert_eq!(replay.status, final_status,);

    println!("\nComplete two-journal replay: PASSED");

    drop(paper);

    assert_eq!(inspect_paper(&journal)?, final_status,);

    let request = encode_request(&BridgeCommand::Status(scope))?;

    fs::write(directory.join("status.rrpc"), request)?;

    println!("\nRead-only inspection: PASSED");

    println!("External status request created.");

    println!("\nPauli/riskrt paper integration complete.");

    println!("No sockets were opened.");

    println!("No exchange orders were transmitted.");

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let directory = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("usage: planck_paper <new-state-directory>")?;

    if arguments.next().is_some() {
        return Err("unexpected command-line arguments".into());
    }

    run(&directory)
}

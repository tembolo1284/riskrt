//! Demonstrate durable paper spot portfolio accounting.
//!
//! No Coinbase or other external execution requests are made.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::ledger::durable::{DurableSpotLedger, LedgerGenesis, inspect_ledger};

use riskrt_crypto::ledger::{
    LedgerEnvironment, LedgerFill, LedgerOrder, LedgerScope, LedgerTerminalEvidence,
    USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR,
};

use riskrt_crypto::{Asset, Side, Units};

fn usd(cents: u128) -> u128 {
    cents * USD_ATOMS_PER_CENT
}

fn format_usd(atoms: u128) -> String {
    let cents = atoms / USD_ATOMS_PER_CENT;

    format!("${}.{:02}", cents / 100, cents % 100)
}

fn scope() -> LedgerScope {
    LedgerScope {
        environment: LedgerEnvironment::Paper,
        venue: "planck-paper".to_owned(),
        account_id: "paper-account-1".to_owned(),
        portfolio_id: "paper-portfolio-1".to_owned(),
    }
}

fn units() -> Units {
    Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    }
}

fn genesis() -> LedgerGenesis {
    LedgerGenesis {
        scope: scope(),

        cash_usd_atoms: 100 * USD_ATOMS_PER_DOLLAR,

        products: BTreeMap::from([(Asset::Btc, units())]),

        balances: BTreeMap::from([(Asset::Btc, 0)]),

        history_capacity: 64,
    }
}

fn order() -> LedgerOrder {
    LedgerOrder {
        scope: scope(),
        approval_id: "paper-approval-1".to_owned(),
        client_order_id: "paper-order-1".to_owned(),
        fingerprint: "a".repeat(64),

        asset: Asset::Btc,

        side: Side::Buy,

        units: units(),

        lots: 100_000,

        limit_ticks: 5_000_000,

        max_fee_usd_atoms: usd(50),
    }
}

fn fill() -> LedgerFill {
    LedgerFill {
        scope: scope(),
        client_order_id: "paper-order-1".to_owned(),
        fingerprint: "a".repeat(64),
        execution_id: "paper-execution-1".to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units: units(),

        lots: 40_000,

        fill_ticks: 5_000_000,

        quote_usd_atoms: usd(2_000),

        fee_usd_atoms: usd(20),

        executed_at: 1_001,
    }
}

fn terminal() -> LedgerTerminalEvidence {
    LedgerTerminalEvidence {
        scope: scope(),
        client_order_id: "paper-order-1".to_owned(),
        fingerprint: "a".repeat(64),
        terminal_id: "paper-terminal-1".to_owned(),

        outcome: TerminalOutcome::Cancelled,

        cumulative_filled_lots: 40_000,

        cumulative_quote_usd_atoms: usd(2_000),

        cumulative_fee_usd_atoms: usd(20),

        terminal_at: 1_002,
    }
}

fn print_state(ledger: &DurableSpotLedger) -> Result<(), Box<dyn Error>> {
    let status = ledger.status()?;

    let view = status.view;

    println!("  Journal sequence: {}", status.last_sequence);

    println!("  Accounting version: {}", view.version);

    println!("  Settled USD: {}", format_usd(view.cash_usd_atoms),);

    println!("  Held USD: {}", format_usd(view.held_usd_atoms),);

    println!("  Available USD: {}", format_usd(view.available_usd_atoms),);

    println!(
        "  BTC inventory atoms: {}",
        view.assets[&Asset::Btc].position_atoms,
    );

    println!("  Active order: {:?}", view.active_order_id,);

    println!(
        "  Reconciliation required: {}",
        view.reconciliation_required,
    );

    Ok(())
}

fn run(path: &Path) -> Result<(), Box<dyn Error>> {
    println!("riskrt durable paper spot accounting");
    println!("=====================================");
    println!("Journal: {}", path.display());

    let mut ledger = DurableSpotLedger::create(path, genesis())?;

    println!("\nOpening portfolio: PASSED");

    print_state(&ledger)?;

    ledger.reserve(order())?;

    assert_eq!(ledger.last_sequence(), 2);

    println!("\nDurable reservation: PASSED");

    print_state(&ledger)?;

    drop(ledger);

    let mut ledger = DurableSpotLedger::recover(path, &scope())?;

    assert_eq!(ledger.last_sequence(), 2);

    assert_eq!(ledger.view()?.held_usd_atoms, usd(5_050),);

    println!("\nReservation recovery: PASSED");

    let fill_receipt = ledger.apply_fill(fill())?;

    println!("\nDurable partial fill: PASSED");

    print_state(&ledger)?;

    drop(ledger);

    let mut ledger = DurableSpotLedger::recover(path, &scope())?;

    assert_eq!(ledger.last_sequence(), 3);

    assert_eq!(ledger.view()?.cash_usd_atoms, usd(7_980),);

    println!("\nPartial-fill recovery: PASSED");

    let duplicate = ledger.apply_fill(fill())?;

    assert_eq!(duplicate, fill_receipt);

    assert_eq!(ledger.last_sequence(), 3);

    println!("Duplicate execution protection: PASSED");

    let terminal_receipt = ledger.reconcile_terminal(terminal())?;

    println!("\nDurable terminal reconciliation: PASSED");

    print_state(&ledger)?;

    drop(ledger);

    let mut ledger = DurableSpotLedger::recover(path, &scope())?;

    assert_eq!(ledger.last_sequence(), 4);

    assert_eq!(ledger.view()?.held_usd_atoms, 0);

    assert!(ledger.view()?.active_order_id.is_none());

    println!("\nTerminal recovery: PASSED");

    let duplicate_terminal = ledger.reconcile_terminal(terminal())?;

    assert_eq!(duplicate_terminal, terminal_receipt);

    assert_eq!(ledger.last_sequence(), 4);

    println!("Duplicate terminal protection: PASSED");

    let mut next_order = order();

    next_order.approval_id = "paper-approval-2".to_owned();

    next_order.client_order_id = "paper-order-2".to_owned();

    next_order.fingerprint = "b".repeat(64);

    ledger.reserve(next_order)?;

    assert_eq!(ledger.last_sequence(), 5);

    assert_eq!(ledger.view()?.available_usd_atoms, usd(2_930),);

    println!("\nNext paper reservation: PASSED");

    print_state(&ledger)?;

    let final_status = ledger.status()?;

    drop(ledger);

    let inspected = inspect_ledger(path)?;

    assert_eq!(inspected, final_status);

    println!("\nRead-only journal inspection: PASSED");

    let recovered = DurableSpotLedger::recover(path, &scope())?;

    assert_eq!(recovered.status()?, final_status);

    println!("Deterministic restart recovery: PASSED");

    println!("\nDurable paper accounting complete.");

    println!("The second synthetic reservation remains active.");

    println!("No exchange order was transmitted.");

    Ok(())
}

fn temporary_path() -> Result<PathBuf, Box<dyn Error>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();

    let directory =
        std::env::temp_dir().join(format!("riskrt-paper-ledger-{}-{now}", std::process::id(),));

    fs::create_dir(&directory)?;

    Ok(directory.join("portfolio.riskl"))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let path = match arguments.next() {
        Some(path) => PathBuf::from(path),

        None => temporary_path()?,
    };

    if arguments.next().is_some() {
        return Err("usage: durable_spot_ledger [journal-path]".into());
    }

    run(&path)
}

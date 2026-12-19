//! Synthetic spot accounting lifecycle.
//!
//! No credentials, networking or real order submission.
//! In-memory reconstruction is demonstrated; disk-backed
//! recovery is outside this example.

use std::collections::BTreeMap;
use std::error::Error;

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::{
    Asset, LedgerEnvironment, LedgerFill, LedgerOrder, LedgerScope, LedgerTerminalEvidence, Side,
    SpotLedger, USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR, Units,
};

const USD: u128 = USD_ATOMS_PER_DOLLAR;

const CENT: u128 = USD_ATOMS_PER_CENT;

const UNITS: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

fn scope() -> LedgerScope {
    LedgerScope {
        environment: LedgerEnvironment::Paper,

        venue: "planck-paper".to_owned(),

        account_id: "paper-account-1".to_owned(),

        portfolio_id: "synthetic-portfolio".to_owned(),
    }
}

fn create_ledger() -> Result<SpotLedger, Box<dyn Error>> {
    Ok(SpotLedger::new(
        scope(),
        100 * USD,
        BTreeMap::from([(Asset::Btc, UNITS)]),
        BTreeMap::from([(Asset::Btc, 0)]),
        64,
    )?)
}

fn usd(atoms: u128) -> String {
    format!("${}.{:018}", atoms / USD, atoms % USD,)
}

fn print_state(title: &str, ledger: &SpotLedger) -> Result<(), Box<dyn Error>> {
    let view = ledger.view()?;

    let btc = view
        .asset(Asset::Btc)
        .expect("BTC is configured in the synthetic portfolio");

    println!();

    println!("{title}");

    println!("----------------------------------------");

    println!("Version: {}", view.version);

    println!("Settled USD: {}", usd(view.cash_usd_atoms));

    println!("Held USD: {}", usd(view.held_usd_atoms));

    println!("Available USD: {}", usd(view.available_usd_atoms));

    println!(
        "BTC inventory: {}.{:08}",
        btc.position_atoms / 100_000_000,
        btc.position_atoms % 100_000_000,
    );

    println!(
        "Risk available USD cents: {}",
        view.risk_available_usd_cents
    );

    println!("Active order: {:?}", view.active_order_id);

    println!("Reconciliation required: {}", view.reconciliation_required);

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("riskrt paper spot accounting demonstration");

    println!("==========================================");

    let mut ledger = create_ledger()?;

    let original = LedgerOrder {
        scope: scope(),

        approval_id: "approval-1".to_owned(),

        client_order_id: "order-1".to_owned(),

        fingerprint: "a".repeat(64),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        lots: 100_000,

        limit_ticks: 5_000_000,

        max_fee_usd_atoms: 50 * CENT,
    };

    let fill = LedgerFill {
        scope: scope(),

        client_order_id: original.client_order_id.clone(),

        fingerprint: original.fingerprint.clone(),

        execution_id: "execution-1".to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        lots: 40_000,

        fill_ticks: 5_000_000,

        quote_usd_atoms: 20 * USD,

        fee_usd_atoms: 20 * CENT,

        executed_at: 1_001,
    };

    let terminal = LedgerTerminalEvidence {
        scope: scope(),

        client_order_id: original.client_order_id.clone(),

        fingerprint: original.fingerprint.clone(),

        terminal_id: "terminal-1".to_owned(),

        outcome: TerminalOutcome::Cancelled,

        cumulative_filled_lots: 40_000,

        cumulative_quote_usd_atoms: 20 * USD,

        cumulative_fee_usd_atoms: 20 * CENT,

        terminal_at: 1_002,
    };

    // 1. Initialize the paper portfolio.

    print_state("Initial portfolio", &ledger)?;

    // 2. Reserve cash for the hypothetical order.

    let reservation = ledger.reserve(original.clone())?;

    assert_eq!(reservation.hold.held_usd_atoms, 50 * USD + 50 * CENT);

    print_state("Order reserved", &ledger)?;

    // 3. Book the partial fill.

    let fill_receipt = ledger.apply_fill(fill.clone())?;

    assert_eq!(fill_receipt.progress.filled_lots, 40_000);

    print_state("Partial fill applied", &ledger)?;

    // 4. Reconcile cancellation of the remainder.

    ledger.reconcile_terminal(terminal.clone())?;

    print_state("Remainder cancelled", &ledger)?;

    let final_view = ledger.view()?;

    assert_eq!(final_view.cash_usd_atoms, 79 * USD + 80 * CENT);

    assert_eq!(final_view.held_usd_atoms, 0);

    assert_eq!(final_view.asset(Asset::Btc).unwrap().position_atoms, 40_000);

    // 5. Duplicate evidence cannot change accounting.

    ledger.apply_fill(fill.clone())?;

    ledger.reconcile_terminal(terminal.clone())?;

    assert_eq!(ledger.view()?, final_view);

    println!();

    println!("Duplicate execution evidence: PASSED");

    // 6. Reconstruct from the same synthetic evidence.

    let mut reconstructed = create_ledger()?;

    reconstructed.reserve(original.clone())?;

    reconstructed.apply_fill(fill)?;

    reconstructed.reconcile_terminal(terminal)?;

    assert_eq!(reconstructed, ledger);

    println!("Deterministic in-memory reconstruction: PASSED");

    // 7. Verify next paper order accounting admission.

    let mut next = original;

    next.approval_id = "approval-2".to_owned();

    next.client_order_id = "order-2".to_owned();

    next.fingerprint = "b".repeat(64);

    let second = ledger.reserve(next)?;

    assert_eq!(second.version, 5);

    print_state("Second paper reservation", &ledger)?;

    println!();

    println!("Second paper reservation: PASSED");

    println!("Paper accounting demonstration complete.");

    println!("No order was transmitted to any venue.");

    Ok(())
}

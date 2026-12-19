use std::collections::BTreeMap;

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::{
    Asset, LedgerEnvironment, LedgerError, LedgerFill, LedgerOrder, LedgerScope,
    LedgerTerminalEvidence, Side, SpotLedger, USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR, Units,
    exact_quote_atoms,
};

const USD: u128 = USD_ATOMS_PER_DOLLAR;

const CENT: u128 = USD_ATOMS_PER_CENT;

const NOW: u64 = 1_000;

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

fn ledger_with_inventory(inventory_atoms: u128) -> SpotLedger {
    SpotLedger::new(
        scope(),
        100 * USD,
        BTreeMap::from([(Asset::Btc, UNITS)]),
        BTreeMap::from([(Asset::Btc, inventory_atoms)]),
        64,
    )
    .unwrap()
}

fn fixture() -> SpotLedger {
    ledger_with_inventory(0)
}

fn order() -> LedgerOrder {
    LedgerOrder {
        scope: scope(),

        approval_id: "approval-1".to_owned(),

        client_order_id: "order-1".to_owned(),

        fingerprint: "a".repeat(64),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        // 0.001 BTC.
        lots: 100_000,

        // USD 50,000 per BTC.
        limit_ticks: 5_000_000,

        // USD 0.50 maximum fee budget.
        max_fee_usd_atoms: 50 * CENT,
    }
}

fn partial_fill() -> LedgerFill {
    LedgerFill {
        scope: scope(),

        client_order_id: "order-1".to_owned(),

        fingerprint: "a".repeat(64),

        execution_id: "execution-1".to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        lots: 40_000,

        fill_ticks: 5_000_000,

        quote_usd_atoms: 20 * USD,

        fee_usd_atoms: 20 * CENT,

        executed_at: NOW + 1,
    }
}

fn cancelled() -> LedgerTerminalEvidence {
    LedgerTerminalEvidence {
        scope: scope(),

        client_order_id: "order-1".to_owned(),

        fingerprint: "a".repeat(64),

        terminal_id: "terminal-1".to_owned(),

        outcome: TerminalOutcome::Cancelled,

        cumulative_filled_lots: 40_000,

        cumulative_quote_usd_atoms: 20 * USD,

        cumulative_fee_usd_atoms: 20 * CENT,

        terminal_at: NOW + 2,
    }
}

fn second_order() -> LedgerOrder {
    let mut next = order();

    next.approval_id = "approval-2".to_owned();

    next.client_order_id = "order-2".to_owned();

    next.fingerprint = "b".repeat(64);

    next
}

#[test]
fn exact_quote_preserves_fractional_cents() {
    // 0.00000001 BTC at USD 0.01 per BTC.
    // Exact quote = USD 0.0000000001.
    assert_eq!(exact_quote_atoms(1, 1, UNITS), Ok(100_000_000));
}

#[test]
fn rejects_unrepresentable_accounting_amounts() {
    let tiny = Units {
        quantity_atoms: 1,
        quantity_scale: 18,
        price_atoms: 1,
        price_scale: 18,
    };

    assert_eq!(
        exact_quote_atoms(1, 1, tiny),
        Err(LedgerError::NonRepresentableAmount)
    );
}

#[test]
fn rejects_live_ledger_initialization() {
    let mut live_scope = scope();

    live_scope.environment = LedgerEnvironment::Live;

    let result = SpotLedger::new(
        live_scope,
        100 * USD,
        BTreeMap::from([(Asset::Btc, UNITS)]),
        BTreeMap::from([(Asset::Btc, 0)]),
        64,
    );

    assert_eq!(result, Err(LedgerError::UnsupportedEnvironment));
}

#[test]
fn reserves_cash_without_modifying_settled_balance() {
    let mut ledger = fixture();

    let receipt = ledger.reserve(order()).unwrap();

    let view = ledger.view().unwrap();

    assert_eq!(receipt.version, 2);

    assert_eq!(view.cash_usd_atoms, 100 * USD);

    assert_eq!(view.held_usd_atoms, 50 * USD + 50 * CENT);

    assert_eq!(view.available_usd_atoms, 49 * USD + 50 * CENT);

    assert_eq!(view.risk_available_usd_cents, 4_950);

    assert!(!view.is_idle());
}

#[test]
fn partial_fill_updates_cash_inventory_and_remaining_hold() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let receipt = ledger.apply_fill(partial_fill()).unwrap();

    let view = ledger.view().unwrap();

    assert_eq!(receipt.version, 3);

    assert_eq!(receipt.progress.filled_lots, 40_000);

    assert_eq!(receipt.progress.hold.remaining_lots, 60_000);

    assert_eq!(view.cash_usd_atoms, 79 * USD + 80 * CENT);

    assert_eq!(view.held_usd_atoms, 30 * USD + 30 * CENT);

    assert_eq!(view.available_usd_atoms, 49 * USD + 50 * CENT);

    assert_eq!(view.asset(Asset::Btc).unwrap().position_atoms, 40_000);
}

#[test]
fn cancels_remainder_and_releases_only_unused_hold() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(partial_fill()).unwrap();

    let receipt = ledger.reconcile_terminal(cancelled()).unwrap();

    let view = ledger.view().unwrap();

    assert_eq!(receipt.version, 4);

    assert_eq!(receipt.released_hold.held_usd_atoms, 30 * USD + 30 * CENT);

    assert_eq!(view.held_usd_atoms, 0);

    assert_eq!(view.cash_usd_atoms, 79 * USD + 80 * CENT);

    assert_eq!(view.available_usd_atoms, 79 * USD + 80 * CENT);

    assert_eq!(view.asset(Asset::Btc).unwrap().position_atoms, 40_000);

    assert!(view.is_idle());

    assert!(!view.reconciliation_required);
}

#[test]
fn duplicate_reservation_returns_original_receipt() {
    let mut ledger = fixture();

    let original = ledger.reserve(order()).unwrap();

    let before = ledger.view().unwrap();

    let duplicate = ledger.reserve(order()).unwrap();

    assert_eq!(duplicate, original);

    assert_eq!(ledger.view().unwrap(), before);
}

#[test]
fn duplicate_fill_is_idempotent_after_terminal_reconciliation() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let original = ledger.apply_fill(partial_fill()).unwrap();

    ledger.reconcile_terminal(cancelled()).unwrap();

    let before = ledger.view().unwrap();

    let duplicate = ledger.apply_fill(partial_fill()).unwrap();

    assert_eq!(duplicate, original);

    assert_eq!(ledger.view().unwrap(), before);
}

#[test]
fn duplicate_terminal_evidence_returns_original_receipt() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(partial_fill()).unwrap();

    let original = ledger.reconcile_terminal(cancelled()).unwrap();

    let before = ledger.view().unwrap();

    let duplicate = ledger.reconcile_terminal(cancelled()).unwrap();

    assert_eq!(duplicate, original);

    assert_eq!(ledger.view().unwrap(), before);
}

#[test]
fn conflicting_fill_blocks_further_reservation() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(partial_fill()).unwrap();

    ledger.reconcile_terminal(cancelled()).unwrap();

    let before = ledger.view().unwrap();

    let mut conflict = partial_fill();

    conflict.fee_usd_atoms += 1;

    assert_eq!(
        ledger.apply_fill(conflict),
        Err(LedgerError::EvidenceConflict)
    );

    let after = ledger.view().unwrap();

    assert_eq!(after.cash_usd_atoms, before.cash_usd_atoms);

    assert_eq!(after.assets, before.assets);

    assert_eq!(after.version, before.version);

    assert!(after.reconciliation_required);

    assert_eq!(
        ledger.reserve(second_order()),
        Err(LedgerError::ReconciliationRequired)
    );
}

#[test]
fn active_order_blocks_new_reservation() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    assert_eq!(
        ledger.reserve(second_order()),
        Err(LedgerError::ActiveOrder)
    );
}

#[test]
fn rejects_overfill_without_posting_cash() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let mut fill = partial_fill();

    fill.lots = 100_001;

    fill.quote_usd_atoms = exact_quote_atoms(fill.lots, fill.fill_ticks, fill.units).unwrap();

    let before = ledger.view().unwrap();

    assert_eq!(ledger.apply_fill(fill), Err(LedgerError::Overfill));

    let after = ledger.view().unwrap();

    assert_eq!(after.cash_usd_atoms, before.cash_usd_atoms);

    assert_eq!(after.assets, before.assets);

    assert_eq!(after.active_hold, before.active_hold);

    assert!(after.reconciliation_required);
}

#[test]
fn rejects_fee_budget_overrun() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let mut fill = partial_fill();

    fill.fee_usd_atoms = 50 * CENT + 1;

    assert_eq!(ledger.apply_fill(fill), Err(LedgerError::FeeBudgetExceeded));

    let view = ledger.view().unwrap();

    assert_eq!(view.cash_usd_atoms, 100 * USD);

    assert!(view.reconciliation_required);
}

#[test]
fn rejects_fill_outside_purchase_limit() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let mut fill = partial_fill();

    fill.fill_ticks += 1;

    assert_eq!(ledger.apply_fill(fill), Err(LedgerError::PriceLimit));
}

#[test]
fn rejects_inconsistent_reported_quote_amount() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let mut fill = partial_fill();

    fill.quote_usd_atoms += 1;

    assert_eq!(ledger.apply_fill(fill), Err(LedgerError::AmountMismatch));
}

#[test]
fn terminal_mismatch_retains_reservation() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(partial_fill()).unwrap();

    let before = ledger.view().unwrap();

    let mut terminal = cancelled();

    terminal.cumulative_filled_lots = 50_000;

    assert_eq!(
        ledger.reconcile_terminal(terminal),
        Err(LedgerError::TerminalMismatch)
    );

    let after = ledger.view().unwrap();

    assert_eq!(after.active_hold, before.active_hold);

    assert_eq!(after.cash_usd_atoms, before.cash_usd_atoms);

    assert!(!after.is_idle());

    assert!(after.reconciliation_required);
}

#[test]
fn full_fill_remains_active_until_terminal_evidence() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let mut fill = partial_fill();

    fill.lots = 100_000;

    fill.quote_usd_atoms = 50 * USD;

    fill.fee_usd_atoms = 50 * CENT;

    ledger.apply_fill(fill).unwrap();

    let before = ledger.view().unwrap();

    assert!(!before.is_idle());

    assert_eq!(
        ledger.reserve(second_order()),
        Err(LedgerError::ActiveOrder)
    );

    let mut terminal = cancelled();

    terminal.outcome = TerminalOutcome::Filled;

    terminal.cumulative_filled_lots = 100_000;

    terminal.cumulative_quote_usd_atoms = 50 * USD;

    terminal.cumulative_fee_usd_atoms = 50 * CENT;

    ledger.reconcile_terminal(terminal).unwrap();

    assert!(ledger.view().unwrap().is_idle());
}

#[test]
fn sell_reserves_and_consumes_inventory() {
    let mut ledger = ledger_with_inventory(100_000);

    let mut sale = order();

    sale.side = Side::Sell;

    let reserved = ledger.reserve(sale).unwrap();

    assert_eq!(reserved.hold.held_base_atoms, 100_000);

    let mut fill = partial_fill();

    fill.side = Side::Sell;

    ledger.apply_fill(fill).unwrap();

    let view = ledger.view().unwrap();

    let btc = view.asset(Asset::Btc).unwrap();

    assert_eq!(btc.position_atoms, 60_000);

    assert_eq!(btc.held_atoms, 60_000);

    assert_eq!(btc.available_atoms, 0);

    assert_eq!(view.cash_usd_atoms, 119 * USD + 80 * CENT);

    ledger.reconcile_terminal(cancelled()).unwrap();

    let view = ledger.view().unwrap();

    assert_eq!(view.asset(Asset::Btc).unwrap().available_atoms, 60_000);
}

#[test]
fn rejects_cross_account_execution_evidence() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    let mut fill = partial_fill();

    fill.scope.account_id = "another-account".to_owned();

    assert_eq!(ledger.apply_fill(fill), Err(LedgerError::ScopeMismatch));

    assert!(ledger.reconciliation_required());
}

#[test]
fn deterministic_reapplication_reconstructs_identical_state() {
    let mut original = fixture();

    original.reserve(order()).unwrap();

    original.apply_fill(partial_fill()).unwrap();

    original.reconcile_terminal(cancelled()).unwrap();

    let mut reconstructed = fixture();

    reconstructed.reserve(order()).unwrap();

    reconstructed.apply_fill(partial_fill()).unwrap();

    reconstructed.reconcile_terminal(cancelled()).unwrap();

    assert_eq!(original, reconstructed);
}

#[test]
fn permits_second_paper_reservation_after_reconciliation() {
    let mut ledger = fixture();

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(partial_fill()).unwrap();

    ledger.reconcile_terminal(cancelled()).unwrap();

    let receipt = ledger.reserve(second_order()).unwrap();

    assert_eq!(receipt.version, 5);

    assert_eq!(ledger.active_order_id(), Some("order-2"));
}

#[test]
fn risk_projection_rounds_inventory_and_cash_conservatively() {
    let units = Units {
        quantity_atoms: 3,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    };

    let ledger = SpotLedger::new(
        scope(),
        CENT + 1,
        BTreeMap::from([(Asset::Btc, units)]),
        BTreeMap::from([(Asset::Btc, 5)]),
        64,
    )
    .unwrap();

    let view = ledger.view().unwrap();

    let btc = view.asset(Asset::Btc).unwrap();

    assert_eq!(view.risk_available_usd_cents, 1);

    assert_eq!(btc.risk_position_lots, 2);

    assert_eq!(btc.risk_available_lots, 1);
}

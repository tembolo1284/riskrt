#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::ledger::durable::{
    DurableLedgerError, DurableSpotLedger, HaltReason, LEDGER_JOURNAL_MAGIC, LedgerGenesis,
    inspect_ledger,
};

use riskrt_crypto::ledger::{
    LedgerEnvironment, LedgerError, LedgerFill, LedgerOrder, LedgerScope, LedgerTerminalEvidence,
    USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR,
};

use riskrt_crypto::{Asset, Side, Units};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new() -> Self {
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);

        let path = std::env::temp_dir().join(format!(
            "riskrt-ledger-test-{}-{sequence}",
            std::process::id(),
        ));

        fs::create_dir(&path).unwrap();

        Self { path }
    }

    fn journal(&self) -> PathBuf {
        self.path.join("portfolio.riskl")
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn usd(cents: u128) -> u128 {
    cents * USD_ATOMS_PER_CENT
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

        history_capacity: 32,
    }
}

fn order() -> LedgerOrder {
    LedgerOrder {
        scope: scope(),
        approval_id: "approval-1".to_owned(),
        client_order_id: "order-1".to_owned(),
        fingerprint: "a".repeat(64),
        asset: Asset::Btc,
        side: Side::Buy,
        units: units(),
        lots: 100_000,
        limit_ticks: 5_000_000,
        max_fee_usd_atoms: usd(50),
    }
}

fn next_order() -> LedgerOrder {
    let mut value = order();

    value.approval_id = "approval-2".to_owned();

    value.client_order_id = "order-2".to_owned();

    value.fingerprint = "b".repeat(64);

    value
}

fn fill() -> LedgerFill {
    LedgerFill {
        scope: scope(),
        client_order_id: "order-1".to_owned(),
        fingerprint: "a".repeat(64),
        execution_id: "execution-1".to_owned(),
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
        client_order_id: "order-1".to_owned(),
        fingerprint: "a".repeat(64),
        terminal_id: "terminal-1".to_owned(),
        outcome: TerminalOutcome::Cancelled,
        cumulative_filled_lots: 40_000,
        cumulative_quote_usd_atoms: usd(2_000),
        cumulative_fee_usd_atoms: usd(20),
        terminal_at: 1_002,
    }
}

fn create(path: &Path) -> DurableSpotLedger {
    DurableSpotLedger::create(path, genesis()).unwrap()
}

fn recover(path: &Path) -> DurableSpotLedger {
    DurableSpotLedger::recover(path, &scope()).unwrap()
}

#[test]
fn opening_state_survives_restart() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let ledger = create(&path);

    assert_eq!(ledger.last_sequence(), 1);

    let original = ledger.status().unwrap();

    drop(ledger);

    let recovered = recover(&path);

    assert_eq!(recovered.status().unwrap(), original,);
}

#[test]
fn reservation_survives_restart() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    assert_eq!(ledger.last_sequence(), 2);

    drop(ledger);

    let recovered = recover(&path);

    let view = recovered.view().unwrap();

    assert_eq!(view.held_usd_atoms, usd(5_050));

    assert_eq!(view.available_usd_atoms, usd(4_950));

    assert_eq!(view.active_order_id.as_deref(), Some("order-1"),);
}

#[test]
fn partial_fill_survives_restart() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(fill()).unwrap();

    assert_eq!(ledger.last_sequence(), 3);

    let original = ledger.status().unwrap();

    drop(ledger);

    let recovered = recover(&path);

    assert_eq!(recovered.status().unwrap(), original,);

    let view = recovered.view().unwrap();

    assert_eq!(view.cash_usd_atoms, usd(7_980));

    assert_eq!(view.held_usd_atoms, usd(3_030));

    assert_eq!(view.available_usd_atoms, usd(4_950));

    assert_eq!(view.assets[&Asset::Btc].position_atoms, 40_000,);
}

#[test]
fn cancellation_releases_only_remaining_hold() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(fill()).unwrap();

    drop(ledger);

    let mut recovered = recover(&path);

    recovered.reconcile_terminal(terminal()).unwrap();

    assert_eq!(recovered.last_sequence(), 4);

    drop(recovered);

    let ledger = recover(&path);

    let view = ledger.view().unwrap();

    assert_eq!(view.cash_usd_atoms, usd(7_980));

    assert_eq!(view.available_usd_atoms, usd(7_980));

    assert_eq!(view.held_usd_atoms, 0);

    assert!(view.active_order_id.is_none());

    assert_eq!(view.assets[&Asset::Btc].position_atoms, 40_000,);
}

#[test]
fn duplicate_reservation_after_restart_is_idempotent() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    let first = ledger.reserve(order()).unwrap();

    drop(ledger);

    let mut recovered = recover(&path);

    let second = recovered.reserve(order()).unwrap();

    assert_eq!(first, second);

    assert_eq!(recovered.last_sequence(), 2);
}

#[test]
fn duplicate_fill_after_restart_is_idempotent() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    let first = ledger.apply_fill(fill()).unwrap();

    drop(ledger);

    let mut recovered = recover(&path);

    let before = recovered.status().unwrap();

    let second = recovered.apply_fill(fill()).unwrap();

    assert_eq!(first, second);

    assert_eq!(recovered.status().unwrap(), before,);

    assert_eq!(recovered.last_sequence(), 3);
}

#[test]
fn duplicate_terminal_after_restart_is_idempotent() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(fill()).unwrap();

    let first = ledger.reconcile_terminal(terminal()).unwrap();

    drop(ledger);

    let mut recovered = recover(&path);

    let second = recovered.reconcile_terminal(terminal()).unwrap();

    assert_eq!(first, second);

    assert_eq!(recovered.last_sequence(), 4);
}

#[test]
fn conflicting_fill_persists_reconciliation_halt() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(fill()).unwrap();

    let original = ledger.view().unwrap();

    let mut conflicting = fill();

    conflicting.fee_usd_atoms = usd(21);

    assert!(matches!(
        ledger.apply_fill(conflicting),
        Err(DurableLedgerError::Ledger(LedgerError::EvidenceConflict,)),
    ));

    assert_eq!(ledger.last_sequence(), 4);

    assert_eq!(ledger.halt_reason(), Some(HaltReason::FillRejected),);

    let halted = ledger.view().unwrap();

    assert_eq!(halted.version, original.version);

    assert_eq!(halted.cash_usd_atoms, original.cash_usd_atoms,);

    assert!(halted.reconciliation_required);

    drop(ledger);

    let recovered = recover(&path);

    assert_eq!(recovered.halt_reason(), Some(HaltReason::FillRejected),);

    assert!(recovered.view().unwrap().reconciliation_required);
}

#[test]
fn rejected_terminal_halt_survives_restart() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(fill()).unwrap();

    let mut incorrect = terminal();

    incorrect.cumulative_filled_lots += 1;

    assert!(ledger.reconcile_terminal(incorrect).is_err());

    assert_eq!(ledger.halt_reason(), Some(HaltReason::TerminalRejected),);

    drop(ledger);

    let mut recovered = recover(&path);

    assert!(recovered.view().unwrap().reconciliation_required);

    assert!(recovered.view().unwrap().active_order_id.is_some());

    // No second order can be admitted.
    assert!(recovered.reserve(next_order()).is_err());
}

#[test]
fn second_valid_order_after_reconciliation() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    ledger.apply_fill(fill()).unwrap();

    ledger.reconcile_terminal(terminal()).unwrap();

    drop(ledger);

    let mut recovered = recover(&path);

    recovered.reserve(next_order()).unwrap();

    assert_eq!(recovered.last_sequence(), 5);

    let view = recovered.view().unwrap();

    assert_eq!(view.available_usd_atoms, usd(2_930));

    assert_eq!(view.active_order_id.as_deref(), Some("order-2"),);
}

#[test]
fn rejects_recovery_with_wrong_account_scope() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    drop(create(&path));

    let mut wrong_scope = scope();

    wrong_scope.account_id = "another-account".to_owned();

    assert!(matches!(
        DurableSpotLedger::recover(&path, &wrong_scope),
        Err(DurableLedgerError::ScopeMismatch),
    ));
}

#[test]
fn rejects_live_genesis() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut value = genesis();

    value.scope.environment = LedgerEnvironment::Live;

    assert!(matches!(
        DurableSpotLedger::create(&path, value),
        Err(DurableLedgerError::Ledger(
            LedgerError::UnsupportedEnvironment,
        )),
    ));

    assert!(!path.exists());
}

#[test]
fn exclusive_writer_blocks_second_writer_and_inspection() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let ledger = create(&path);

    assert!(matches!(
        DurableSpotLedger::recover(&path, &scope()),
        Err(DurableLedgerError::LockBusy),
    ));

    assert!(matches!(
        inspect_ledger(&path),
        Err(DurableLedgerError::LockBusy),
    ));

    drop(ledger);

    assert!(inspect_ledger(&path).is_ok());
}

#[test]
fn hard_link_cannot_bypass_writer_ownership() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let alias = directory.path.join("alias.riskl");

    let ledger = create(&path);

    fs::hard_link(&path, &alias).unwrap();

    assert!(matches!(
        DurableSpotLedger::recover(&alias, &scope()),
        Err(DurableLedgerError::LockBusy),
    ));

    drop(ledger);

    assert!(inspect_ledger(&alias).is_ok());
}

#[test]
fn inspection_does_not_modify_journal() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    let expected = ledger.status().unwrap();

    drop(ledger);

    let before = fs::read(&path).unwrap();

    let inspected = inspect_ledger(&path).unwrap();

    let after = fs::read(&path).unwrap();

    assert_eq!(expected, inspected);

    assert_eq!(before, after);
}

#[test]
fn opening_existing_journal_never_overwrites() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    drop(create(&path));

    let before = fs::read(&path).unwrap();

    assert!(DurableSpotLedger::create(&path, genesis()).is_err());

    assert_eq!(before, fs::read(&path).unwrap());
}

#[test]
fn rejects_truncated_journal() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    ledger.reserve(order()).unwrap();

    drop(ledger);

    let mut bytes = fs::read(&path).unwrap();

    bytes.pop();

    fs::write(&path, bytes).unwrap();

    assert!(matches!(
        inspect_ledger(&path),
        Err(DurableLedgerError::TruncatedFrame),
    ));
}

#[test]
fn rejects_corrupt_journal_checksum() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    drop(create(&path));

    let mut bytes = fs::read(&path).unwrap();

    let last = bytes.len() - 1;

    bytes[last] ^= 1;

    fs::write(&path, bytes).unwrap();

    assert!(matches!(
        inspect_ledger(&path),
        Err(DurableLedgerError::BadChecksum),
    ));
}

#[test]
fn rejects_missing_genesis() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    fs::write(&path, LEDGER_JOURNAL_MAGIC).unwrap();

    assert!(matches!(
        inspect_ledger(&path),
        Err(DurableLedgerError::MissingGenesis),
    ));
}

#[test]
fn rejects_incompatible_journal_format() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    fs::write(&path, b"RRTJ0001").unwrap();

    assert!(matches!(
        inspect_ledger(&path),
        Err(DurableLedgerError::BadMagic),
    ));
}

#[test]
fn external_length_change_poisons_writer() {
    let directory = TestDirectory::new();

    let path = directory.journal();

    let mut ledger = create(&path);

    // Deliberately bypass the cooperative locking protocol
    // to simulate an external writer.
    let mut outsider = OpenOptions::new().append(true).open(&path).unwrap();

    outsider.write_all(&[0]).unwrap();

    outsider.sync_all().unwrap();

    drop(outsider);

    assert!(matches!(
        ledger.reserve(order()),
        Err(DurableLedgerError::ExternalModification),
    ));

    assert!(ledger.is_poisoned());

    assert!(matches!(ledger.view(), Err(DurableLedgerError::Poisoned),));

    assert!(matches!(
        ledger.reserve(order()),
        Err(DurableLedgerError::Poisoned),
    ));
}

#![cfg(unix)]

#[path = "support/paper.rs"]
mod fixture;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::ledger::{LedgerEnvironment, USD_ATOMS_PER_CENT};

use riskrt_crypto::ledger::durable::{DurableLedgerError, HaltReason};

use riskrt_crypto::ledger::durable::paper::{
    AdmissionCommand, PaperCoordinator, PaperError, inspect_paper,
};

use riskrt_crypto::{Asset, Reject};

use fixture::scenario;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);

        let path = std::env::temp_dir().join(format!(
            "riskrt-paper-test-{}-{sequence}",
            std::process::id(),
        ));

        fs::create_dir(&path).unwrap();

        Self(path)
    }

    fn journal(&self) -> PathBuf {
        self.0.join("paper.riskp")
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn next_command(original: &AdmissionCommand) -> AdmissionCommand {
    let mut command = original.clone();

    command.intent.order.approval_id = "approval-2".to_owned();

    command.intent.order.client_order_id = "order-2".to_owned();

    command.intent.order.fingerprint = "b".repeat(64);

    command.intent.proposal_id = "proposal-2".to_owned();

    command.market.sequence = 2;

    command.now = 1_004;

    for mark in command.market.marks.values_mut() {
        mark.observed_at = command.now;
    }

    command
}

#[test]
fn admission_and_reservation_share_one_event() {
    let directory = Directory::new();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    let admission = paper.admit(scenario.command).unwrap();

    assert_eq!(paper.last_sequence(), 2);

    assert_eq!(admission.assessment.limit_notional_cents, 5_000,);

    let status = paper.status().unwrap();

    assert_eq!(status.approval_count, 1);

    assert_eq!(status.ledger.held_usd_atoms, 5_050 * USD_ATOMS_PER_CENT,);

    assert!(paper.approval("approval-1").unwrap().unwrap().is_reserved());
}

#[test]
fn admission_duplicate_does_not_reserve_twice() {
    let directory = Directory::new();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    let first = paper.admit(scenario.command.clone()).unwrap();

    let second = paper.admit(scenario.command).unwrap();

    assert_eq!(first, second);

    assert_eq!(paper.last_sequence(), 2);
}

#[test]
fn conflicting_admission_persists_halt() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let mut paper = PaperCoordinator::create(&path, scenario.genesis).unwrap();

    paper.admit(scenario.command.clone()).unwrap();

    let mut conflicting = scenario.command;

    conflicting.intent.order.lots -= 1;

    assert!(matches!(
        paper.admit(conflicting),
        Err(PaperError::DuplicateIdentity),
    ));

    assert_eq!(paper.last_sequence(), 3);

    drop(paper);

    let recovered = PaperCoordinator::recover(&path, &scope).unwrap();

    assert_eq!(
        recovered.status().unwrap().halt_reason,
        Some(HaltReason::ReservationConflict),
    );
}

#[test]
fn stale_market_is_rejected_without_reservation() {
    let directory = Directory::new();

    let mut scenario = scenario();

    scenario.command.now = 1_011;

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    assert!(matches!(
        paper.admit(scenario.command),
        Err(PaperError::Risk(Reject::StaleEvidence,)),
    ));

    assert_eq!(paper.last_sequence(), 1);

    assert_eq!(paper.status().unwrap().ledger.held_usd_atoms, 0,);
}

#[test]
fn incomplete_market_is_rejected() {
    let directory = Directory::new();

    let mut scenario = scenario();

    scenario.command.market.complete = false;

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    assert!(matches!(
        paper.admit(scenario.command),
        Err(PaperError::InvalidMarket),
    ));
}

#[test]
fn disabled_policy_rejects_paper_order() {
    let directory = Directory::new();

    let mut scenario = scenario();

    scenario.genesis.policy.enabled = false;

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    assert!(matches!(
        paper.admit(scenario.command),
        Err(PaperError::Risk(Reject::Disabled)),
    ));

    assert_eq!(paper.last_sequence(), 1);
}

#[test]
fn fee_budget_must_match_policy() {
    let directory = Directory::new();

    let mut scenario = scenario();

    scenario.command.intent.order.max_fee_usd_atoms = 0;

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    assert!(matches!(
        paper.admit(scenario.command),
        Err(PaperError::FeeBudgetMismatch),
    ));

    assert_eq!(paper.last_sequence(), 1);
}

#[test]
fn consumption_requires_exact_intent() {
    let directory = Directory::new();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    paper.admit(scenario.command.clone()).unwrap();

    let mut intent = scenario.command.intent;

    intent.order.limit_ticks -= 1;

    assert!(matches!(
        paper.consume(intent, 1_001),
        Err(PaperError::IntentMismatch),
    ));

    assert_eq!(paper.last_sequence(), 2);
}

#[test]
fn expired_approval_cannot_be_consumed() {
    let directory = Directory::new();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    let admission = paper.admit(scenario.command.clone()).unwrap();

    assert!(matches!(
        paper.consume(scenario.command.intent, admission.expires_at,),
        Err(PaperError::Expired),
    ));

    // Expiry does not silently release resources.
    assert!(paper.status().unwrap().ledger.active_order_id.is_some());
}

#[test]
fn consumption_is_single_use_after_restart() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let mut paper = PaperCoordinator::create(&path, scenario.genesis).unwrap();

    paper.admit(scenario.command.clone()).unwrap();

    paper
        .consume(scenario.command.intent.clone(), 1_001)
        .unwrap();

    assert_eq!(paper.last_sequence(), 3);

    drop(paper);

    let mut recovered = PaperCoordinator::recover(&path, &scope).unwrap();

    assert!(matches!(
        recovered.consume(scenario.command.intent, 1_001,),
        Err(PaperError::AlreadyConsumed),
    ));

    assert_eq!(recovered.last_sequence(), 3);
}

#[test]
fn fill_before_consumption_persists_halt() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let mut paper = PaperCoordinator::create(&path, scenario.genesis).unwrap();

    paper.admit(scenario.command).unwrap();

    assert!(matches!(
        paper.apply_fill(scenario.fill),
        Err(PaperError::NotConsumed),
    ));

    drop(paper);

    let recovered = PaperCoordinator::recover(&path, &scope).unwrap();

    let status = recovered.status().unwrap();

    assert_eq!(status.halt_reason, Some(HaltReason::FillRejected),);

    assert_eq!(status.ledger.assets[&Asset::Btc].position_atoms, 0,);
}

#[test]
fn duplicate_fill_after_restart_is_idempotent() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let mut paper = PaperCoordinator::create(&path, scenario.genesis).unwrap();

    paper.admit(scenario.command.clone()).unwrap();

    paper.consume(scenario.command.intent, 1_001).unwrap();

    let receipt = paper.apply_fill(scenario.fill.clone()).unwrap();

    drop(paper);

    let mut recovered = PaperCoordinator::recover(&path, &scope).unwrap();

    let before = recovered.status().unwrap();

    let duplicate = recovered.apply_fill(scenario.fill).unwrap();

    assert_eq!(receipt, duplicate);

    assert_eq!(recovered.status().unwrap(), before,);

    assert_eq!(recovered.last_sequence(), 4);
}

#[test]
fn unconsumed_reservation_can_close_as_not_submitted() {
    let directory = Directory::new();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    paper.admit(scenario.command).unwrap();

    let mut terminal = scenario.terminal;

    terminal.outcome = TerminalOutcome::NotSubmitted;

    terminal.cumulative_filled_lots = 0;

    terminal.cumulative_quote_usd_atoms = 0;

    terminal.cumulative_fee_usd_atoms = 0;

    paper.reconcile_terminal(terminal).unwrap();

    let status = paper.status().unwrap();

    assert_eq!(
        status.ledger.available_usd_atoms,
        10_000 * USD_ATOMS_PER_CENT,
    );

    assert!(status.ledger.active_order_id.is_none());
}

#[test]
fn complete_paper_lifecycle_survives_recovery() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let mut paper = PaperCoordinator::create(&path, scenario.genesis).unwrap();

    paper.admit(scenario.command.clone()).unwrap();

    paper
        .consume(scenario.command.intent.clone(), 1_001)
        .unwrap();

    paper.apply_fill(scenario.fill.clone()).unwrap();

    paper.reconcile_terminal(scenario.terminal.clone()).unwrap();

    let closed = paper.status().unwrap();

    assert_eq!(closed.last_sequence, 5);

    assert_eq!(closed.ledger.cash_usd_atoms, 7_980 * USD_ATOMS_PER_CENT,);

    assert_eq!(closed.ledger.assets[&Asset::Btc].position_atoms, 40_000,);

    assert!(closed.ledger.active_order_id.is_none());

    drop(paper);

    let mut recovered = PaperCoordinator::recover(&path, &scope).unwrap();

    assert_eq!(recovered.status().unwrap(), closed);

    recovered.apply_fill(scenario.fill).unwrap();

    recovered.reconcile_terminal(scenario.terminal).unwrap();

    assert_eq!(recovered.last_sequence(), 5);

    let second = next_command(&scenario.command);

    recovered.admit(second).unwrap();

    assert_eq!(recovered.last_sequence(), 6);

    assert_eq!(
        recovered.status().unwrap().ledger.available_usd_atoms,
        2_930 * USD_ATOMS_PER_CENT,
    );
}

#[test]
fn rejects_conflicting_terminal_evidence() {
    let directory = Directory::new();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    paper.admit(scenario.command.clone()).unwrap();

    paper.consume(scenario.command.intent, 1_001).unwrap();

    paper.apply_fill(scenario.fill).unwrap();

    let mut terminal = scenario.terminal;

    terminal.cumulative_filled_lots += 1;

    assert!(paper.reconcile_terminal(terminal).is_err());

    assert_eq!(
        paper.status().unwrap().halt_reason,
        Some(HaltReason::TerminalRejected),
    );

    assert!(paper.status().unwrap().ledger.active_order_id.is_some());
}

#[test]
fn rejects_market_sequence_reuse_for_new_admission() {
    let directory = Directory::new();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(directory.journal(), scenario.genesis).unwrap();

    paper.admit(scenario.command.clone()).unwrap();

    paper
        .consume(scenario.command.intent.clone(), 1_001)
        .unwrap();

    paper.apply_fill(scenario.fill).unwrap();

    paper.reconcile_terminal(scenario.terminal).unwrap();

    let mut second = next_command(&scenario.command);

    second.market.sequence = 1;

    assert!(matches!(
        paper.admit(second),
        Err(PaperError::MarketRegression),
    ));
}

#[test]
fn exclusive_owner_blocks_recovery_and_inspection() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let paper = PaperCoordinator::create(&path, scenario.genesis).unwrap();

    assert!(matches!(
        PaperCoordinator::recover(&path, &scope),
        Err(PaperError::Durable(DurableLedgerError::LockBusy,)),
    ));

    assert!(matches!(
        inspect_paper(&path),
        Err(PaperError::Durable(DurableLedgerError::LockBusy,)),
    ));

    drop(paper);

    assert!(inspect_paper(&path).is_ok());
}

#[test]
fn read_only_inspection_preserves_bytes() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let mut paper = PaperCoordinator::create(&path, scenario.genesis).unwrap();

    paper.admit(scenario.command).unwrap();

    let expected = paper.status().unwrap();

    drop(paper);

    let before = fs::read(&path).unwrap();

    assert_eq!(inspect_paper(&path).unwrap(), expected,);

    assert_eq!(before, fs::read(&path).unwrap());
}

#[test]
fn rejects_wrong_recovery_scope() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let mut scope = scenario.genesis.ledger.scope.clone();

    drop(PaperCoordinator::create(&path, scenario.genesis).unwrap());

    scope.account_id = "wrong-account".to_owned();

    assert!(matches!(
        PaperCoordinator::recover(&path, &scope),
        Err(PaperError::ScopeMismatch),
    ));
}

#[test]
fn rejects_corrupted_journal() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    drop(PaperCoordinator::create(&path, scenario.genesis).unwrap());

    let mut bytes = fs::read(&path).unwrap();

    let last = bytes.len() - 1;

    bytes[last] ^= 1;

    fs::write(&path, bytes).unwrap();

    assert!(matches!(
        inspect_paper(&path),
        Err(PaperError::Durable(DurableLedgerError::BadChecksum,)),
    ));
}

#[test]
fn rejects_live_account_genesis() {
    let directory = Directory::new();

    let mut scenario = scenario();

    scenario.genesis.ledger.scope.environment = LedgerEnvironment::Live;

    assert!(PaperCoordinator::create(directory.journal(), scenario.genesis,).is_err());

    assert!(!directory.journal().exists());
}

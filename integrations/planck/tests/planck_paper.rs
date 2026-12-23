#![cfg(unix)]

#[path = "../fixtures/mod.rs"]
mod fixture;

use std::fs;
use std::path::PathBuf;

use std::sync::atomic::{AtomicU64, Ordering};

use pauli_planck::ReconciledBook;

use riskrt_crypto::{Asset, Side};

use riskrt_crypto::ledger::USD_ATOMS_PER_CENT;

use riskrt_crypto::ledger::durable::paper::{PaperCoordinator, PaperError};

use riskrt_planck::{
    IntegrationError, admit_registered, bind_intent, consume_registered, normalize_evidence,
    reconcile_registered, verify_intent,
};

use fixture::Fixture;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);

        let path =
            std::env::temp_dir().join(format!("riskrt-planck-{}-{sequence}", std::process::id(),));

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

fn admit(
    paper: &mut PaperCoordinator,
    pauli: &Fixture,
) -> riskrt_crypto::ledger::durable::paper::PaperAdmission {
    admit_registered(
        paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        fixture::correlation(),
        fixture::market(),
        1_000,
    )
    .unwrap()
}

fn consume(
    paper: &mut PaperCoordinator,
    pauli: &Fixture,
    intent: &riskrt_crypto::ledger::durable::paper::PaperIntent,
) {
    consume_registered(
        paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        intent,
        fixture::clock(),
        1_001,
    )
    .unwrap();
}

#[test]
fn registered_order_preserves_exact_economics() {
    let directory = Directory::new();

    let pauli = Fixture::create(&directory.0).unwrap();

    let book = ReconciledBook::rebuild(&pauli.registry, &pauli.reports).unwrap();

    let intent = bind_intent(&book, pauli.wire_client_id, fixture::correlation()).unwrap();

    assert_eq!(intent.order.asset, Asset::Btc);

    assert_eq!(intent.order.side, Side::Buy);

    assert_eq!(intent.order.units, fixture::units(),);

    assert_eq!(intent.order.lots, fixture::LOTS,);

    assert_eq!(intent.order.limit_ticks, fixture::PRICE_TICKS,);

    assert_eq!(intent.order.fingerprint.len(), 64,);

    assert_eq!(intent.order.scope.venue, "planck:crypto-integration-001",);
}

#[test]
fn fictional_asset_is_not_relabelled_as_crypto() {
    let directory = Directory::new();

    let pauli = Fixture::create_with_symbol(&directory.0, "PAPER-ASSET-USD").unwrap();

    let book = ReconciledBook::rebuild(&pauli.registry, &pauli.reports).unwrap();

    assert!(matches!(
        bind_intent(&book, pauli.wire_client_id, fixture::correlation(),),
        Err(IntegrationError::UnsupportedProduct),
    ));
}

#[test]
fn changing_clock_mapping_changes_fingerprint() {
    let directory = Directory::new();

    let pauli = Fixture::create(&directory.0).unwrap();

    let book = ReconciledBook::rebuild(&pauli.registry, &pauli.reports).unwrap();

    let original = bind_intent(&book, pauli.wire_client_id, fixture::correlation()).unwrap();

    let mut changed = fixture::clock();

    changed.unix_origin_seconds += 1;

    assert!(matches!(
        verify_intent(&book, pauli.wire_client_id, &original, changed,),
        Err(IntegrationError::IntentMismatch),
    ));
}

#[test]
fn riskadmission_reserves_exact_registered_order() {
    let directory = Directory::new();

    let pauli = Fixture::create(&directory.0).unwrap();

    let mut paper = PaperCoordinator::create(directory.journal(), fixture::genesis()).unwrap();

    let admission = admit(&mut paper, &pauli);

    assert_eq!(admission.assessment.limit_notional_cents, 5_000,);

    assert_eq!(
        paper.status().unwrap().ledger.held_usd_atoms,
        5_050 * USD_ATOMS_PER_CENT,
    );

    assert_eq!(paper.last_sequence(), 2);
}

#[test]
fn duplicate_consumption_is_rejected() {
    let directory = Directory::new();

    let pauli = Fixture::create(&directory.0).unwrap();

    let mut paper = PaperCoordinator::create(directory.journal(), fixture::genesis()).unwrap();

    let admission = admit(&mut paper, &pauli);

    consume(&mut paper, &pauli, &admission.intent);

    assert!(matches!(
        consume_registered(
            &mut paper,
            &pauli.registry,
            &pauli.reports,
            pauli.wire_client_id,
            &admission.intent,
            fixture::clock(),
            1_001,
        ),
        Err(IntegrationError::Paper(PaperError::AlreadyConsumed,)),
    ));

    assert_eq!(paper.last_sequence(), 3);
}

#[test]
fn acceptance_before_risk_consumption_halts() {
    let directory = Directory::new();

    let mut pauli = Fixture::create(&directory.0).unwrap();

    let mut paper = PaperCoordinator::create(directory.journal(), fixture::genesis()).unwrap();

    admit(&mut paper, &pauli);

    pauli.accept().unwrap();

    assert!(
        reconcile_registered(
            &mut paper,
            &pauli.registry,
            &pauli.reports,
            pauli.wire_client_id,
            "approval-1",
            fixture::clock(),
        )
        .is_err()
    );

    let status = paper.status().unwrap();

    assert!(status.ledger.reconciliation_required);

    assert!(status.ledger.active_order_id.is_some());
}

#[test]
fn unobserved_order_does_not_release_reservation() {
    let directory = Directory::new();

    let pauli = Fixture::create(&directory.0).unwrap();

    let mut paper = PaperCoordinator::create(directory.journal(), fixture::genesis()).unwrap();

    let admission = admit(&mut paper, &pauli);

    consume(&mut paper, &pauli, &admission.intent);

    let receipt = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )
    .unwrap();

    assert_eq!(receipt.newly_committed_records, 0,);

    assert!(!receipt.terminal_reconciled);

    assert!(receipt.status.ledger.active_order_id.is_some());
}

#[test]
fn normalized_execution_uses_exact_fixed_point_amounts() {
    let directory = Directory::new();

    let mut pauli = Fixture::create(&directory.0).unwrap();

    let book = ReconciledBook::rebuild(&pauli.registry, &pauli.reports).unwrap();

    let intent = bind_intent(&book, pauli.wire_client_id, fixture::correlation()).unwrap();

    pauli.accept().unwrap();

    pauli.partial().unwrap();

    let evidence = normalize_evidence(
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        &intent,
        fixture::clock(),
    )
    .unwrap();

    assert_eq!(evidence.fills.len(), 1);

    let fill = &evidence.fills[0];

    assert_eq!(fill.lots, 40_000,);

    assert_eq!(fill.quote_usd_atoms, 2_000 * USD_ATOMS_PER_CENT,);

    assert_eq!(fill.fee_usd_atoms, 0);

    assert_eq!(fill.executed_at, 1_002);

    assert!(evidence.terminal.is_none());
}

#[test]
fn complete_lifecycle_recovers_across_both_journals() {
    let directory = Directory::new();

    let mut pauli = Fixture::create(&directory.0).unwrap();

    let mut paper = PaperCoordinator::create(directory.journal(), fixture::genesis()).unwrap();

    let admission = admit(&mut paper, &pauli);

    consume(&mut paper, &pauli, &admission.intent);

    pauli.accept().unwrap();

    pauli.partial().unwrap();

    let partial = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )
    .unwrap();

    assert_eq!(partial.newly_committed_records, 1,);

    assert_eq!(
        partial.status.ledger.cash_usd_atoms,
        8_000 * USD_ATOMS_PER_CENT,
    );

    assert_eq!(
        partial.status.ledger.held_usd_atoms,
        3_050 * USD_ATOMS_PER_CENT,
    );

    assert_eq!(
        partial.status.ledger.available_usd_atoms,
        4_950 * USD_ATOMS_PER_CENT,
    );

    drop(paper);

    drop(pauli);

    let mut pauli = Fixture::recover(&directory.0).unwrap();

    let scope = fixture::genesis().ledger.scope;

    let mut paper = PaperCoordinator::recover(directory.journal(), &scope).unwrap();

    let duplicate = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )
    .unwrap();

    assert_eq!(duplicate.newly_committed_records, 0,);

    assert_eq!(duplicate.status, partial.status,);

    pauli.cancel().unwrap();

    let terminal = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )
    .unwrap();

    assert_eq!(terminal.newly_committed_records, 1,);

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

    assert!(terminal.status.ledger.active_order_id.is_none());

    drop(paper);

    drop(pauli);

    let pauli = Fixture::recover(&directory.0).unwrap();

    let mut paper = PaperCoordinator::recover(directory.journal(), &scope).unwrap();

    let replayed = reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )
    .unwrap();

    assert_eq!(replayed.newly_committed_records, 0,);

    assert_eq!(replayed.status, terminal.status,);
}

#[test]
fn regressed_report_history_establishes_durable_halt() {
    let directory = Directory::new();

    let mut pauli = Fixture::create(&directory.0).unwrap();

    let mut paper = PaperCoordinator::create(directory.journal(), fixture::genesis()).unwrap();

    let admission = admit(&mut paper, &pauli);

    consume(&mut paper, &pauli, &admission.intent);

    pauli.accept().unwrap();

    pauli.partial().unwrap();

    reconcile_registered(
        &mut paper,
        &pauli.registry,
        &pauli.reports,
        pauli.wire_client_id,
        "approval-1",
        fixture::clock(),
    )
    .unwrap();

    let old_reports = pauli
        .empty_reports(&directory.0.join("older-reports.journal"))
        .unwrap();

    assert!(matches!(
        reconcile_registered(
            &mut paper,
            &pauli.registry,
            &old_reports,
            pauli.wire_client_id,
            "approval-1",
            fixture::clock(),
        ),
        Err(IntegrationError::EvidenceRegression),
    ));

    let status = paper.status().unwrap();

    assert!(status.ledger.reconciliation_required);

    drop(paper);

    let recovered =
        PaperCoordinator::recover(directory.journal(), &fixture::genesis().ledger.scope).unwrap();

    assert!(recovered.status().unwrap().ledger.reconciliation_required);
}

#[test]
fn rejected_order_without_timestamp_retains_hold() {
    let directory = Directory::new();

    let mut pauli = Fixture::create(&directory.0).unwrap();

    let mut paper = PaperCoordinator::create(directory.journal(), fixture::genesis()).unwrap();

    let admission = admit(&mut paper, &pauli);

    consume(&mut paper, &pauli, &admission.intent);

    pauli.reject().unwrap();

    assert!(matches!(
        reconcile_registered(
            &mut paper,
            &pauli.registry,
            &pauli.reports,
            pauli.wire_client_id,
            "approval-1",
            fixture::clock(),
        ),
        Err(IntegrationError::MissingTerminalTimestamp),
    ));

    let status = paper.status().unwrap();

    assert!(status.ledger.reconciliation_required);

    assert_eq!(status.ledger.held_usd_atoms, 5_050 * USD_ATOMS_PER_CENT,);
}

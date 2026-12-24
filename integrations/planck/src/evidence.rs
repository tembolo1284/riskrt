//! Normalize and reconcile durable Pauli Planck
//! execution evidence against riskrt.

use std::collections::BTreeSet;

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{OrderRegistry, ReconciledBook, ReportJournal};

use planck_wire::VenueMessage;

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::ledger::{LedgerFill, LedgerTerminalEvidence, exact_quote_atoms};

use riskrt_crypto::ledger::durable::HaltReason;

use riskrt_crypto::ledger::durable::paper::{PaperCoordinator, PaperIntent, PaperStatus};

use crate::{IntegrationError as Error, ReportClock, verify_intent};

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedEvidence {
    pub status: OrderStatus,

    pub accepted_at: Option<u64>,

    pub fills: Vec<LedgerFill>,

    pub terminal: Option<LedgerTerminalEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciliationReceipt {
    pub observed_fills: usize,

    pub newly_committed_records: u64,

    pub terminal_reconciled: bool,

    pub status: PaperStatus,
}

// Old experiments used a decimal login epoch. Reserve a distinct namespace
// for scopes created from a managed venue's 128-bit history.
fn namespace(instance: &str, epoch: u64) -> Result<String> {
    let Some(id) = instance.strip_prefix("managed-v1-") else {
        return Ok(epoch.to_string());
    };
    if id.len() != 32
        || !id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || id.bytes().all(|b| b == b'0')
    {
        return Err(Error::InvalidIdentity);
    }
    Ok(format!("h{id}"))
}

/// Build a complete normalized projection from the
/// durable Pauli report journal.
///
/// Reports are processed in their original report
/// sequence order, not arbitrary match ID order.
pub fn normalize_evidence(
    registry: &OrderRegistry,
    reports: &ReportJournal,
    wire_client_id: u64,
    intent: &PaperIntent,
    clock: ReportClock,
) -> Result<NormalizedEvidence> {
    let book = ReconciledBook::rebuild(registry, reports)?;

    verify_intent(&book, wire_client_id, intent, clock)?;

    let reconciled = book.get(wire_client_id).ok_or(Error::UnknownOrder)?;

    let checkpoint = book.checkpoint();
    let key = namespace(checkpoint.scope().instance_id(), checkpoint.epoch().get())?;
    let client = checkpoint.client_id().get();

    let order = &intent.order;

    let venue_order_id = reconciled.venue_order_id();

    let accepted_at = reconciled
        .accepted()
        .map(|report| clock.unix_seconds(report.timestamp))
        .transpose()?;

    let mut seen = BTreeSet::new();

    let mut fills = Vec::new();

    let mut total_lots = 0_u64;

    let mut total_quote_atoms = 0_u128;

    let mut final_fill_at = None;

    for record in reports.reports() {
        let VenueMessage::Executed(execution) = record.message else {
            continue;
        };

        if Some(execution.order_id) != venue_order_id {
            continue;
        }

        if reconciled.executions().get(&execution.match_id) != Some(&execution) {
            return Err(Error::InvalidEvidence(
                "execution differs from reconciled history",
            ));
        }

        if !seen.insert(execution.match_id) {
            // The Pauli reconstruction already verified
            // that repeated match evidence is identical.
            continue;
        }

        let lots = u64::from(execution.qty);

        let ticks = u64::try_from(execution.price)
            .map_err(|_| Error::InvalidEvidence("negative execution price"))?;

        if lots == 0 || ticks == 0 {
            return Err(Error::InvalidEvidence("zero execution quantity or price"));
        }

        let executed_at = clock.unix_seconds(execution.timestamp)?;

        if accepted_at.is_some_and(|at| executed_at < at) {
            return Err(Error::InvalidEvidence("execution predates acceptance"));
        }

        let quote_usd_atoms = exact_quote_atoms(lots, ticks, order.units)?;

        total_lots = total_lots
            .checked_add(lots)
            .ok_or(Error::ArithmeticOverflow)?;

        total_quote_atoms = total_quote_atoms
            .checked_add(quote_usd_atoms)
            .ok_or(Error::ArithmeticOverflow)?;

        if total_lots > order.lots {
            return Err(Error::InvalidEvidence("execution quantity exceeds order"));
        }

        final_fill_at = Some(final_fill_at.unwrap_or(0_u64).max(executed_at));

        let execution_id = format!(
            "planck:{key}:{client}:{}:{}",
            execution.order_id, execution.match_id,
        );

        fills.push(LedgerFill {
            scope: order.scope.clone(),

            client_order_id: order.client_order_id.clone(),

            fingerprint: order.fingerprint.clone(),

            execution_id,

            asset: order.asset,

            side: order.side,

            units: order.units,

            lots,

            fill_ticks: ticks,

            quote_usd_atoms,

            // Planck paper v1 has no execution fee
            // fields. Actual simulated fees are zero.
            fee_usd_atoms: 0,

            executed_at,
        });
    }

    if fills.len() != reconciled.execution_count() || total_lots != reconciled.filled_lots() {
        return Err(Error::InvalidEvidence("execution history is incomplete"));
    }

    let status = reconciled.status();

    let terminal_details = match status {
        OrderStatus::Filled => {
            if total_lots != order.lots || reconciled.open_lots() != Some(0) {
                return Err(Error::InvalidEvidence("filled order quantity mismatch"));
            }

            let terminal_at =
                final_fill_at.ok_or(Error::InvalidEvidence("filled order has no execution"))?;

            Some((TerminalOutcome::Filled, terminal_at, "filled"))
        }

        OrderStatus::Cancelled => {
            let canceled = reconciled
                .canceled()
                .ok_or(Error::InvalidEvidence("missing cancellation report"))?;

            if total_lots.checked_add(u64::from(canceled.qty)) != Some(order.lots)
                || reconciled.open_lots() != Some(0)
            {
                return Err(Error::InvalidEvidence("cancellation quantity mismatch"));
            }

            let terminal_at = clock.unix_seconds(canceled.timestamp)?;

            if final_fill_at.is_some_and(|at| terminal_at < at) {
                return Err(Error::InvalidEvidence("cancellation predates execution"));
            }

            if accepted_at.is_some_and(|at| terminal_at < at) {
                return Err(Error::InvalidEvidence("cancellation predates acceptance"));
            }

            Some((TerminalOutcome::Cancelled, terminal_at, "cancelled"))
        }

        OrderStatus::Rejected => {
            // The current Planck rejection message
            // has no timestamp. Do not fabricate a
            // terminal time from a recovery clock.
            return Err(Error::MissingTerminalTimestamp);
        }

        // Created is not proof that an order was never
        // submitted. Working and partial states also
        // cannot release the remaining reservation.
        _ => None,
    };

    // Preserve legacy terminal IDs, including their wire order number.
    let terminal_order = if key.starts_with('h') && terminal_details.is_some() {
        venue_order_id.ok_or(Error::InvalidEvidence("missing venue order"))?
    } else {
        wire_client_id
    };
    let terminal = terminal_details.map(|(outcome, terminal_at, label)| LedgerTerminalEvidence {
        scope: order.scope.clone(),

        client_order_id: order.client_order_id.clone(),

        fingerprint: order.fingerprint.clone(),

        terminal_id: format!("planck:{key}:{client}:{terminal_order}:{label}"),

        outcome,

        cumulative_filled_lots: total_lots,

        cumulative_quote_usd_atoms: total_quote_atoms,

        cumulative_fee_usd_atoms: 0,

        terminal_at,
    });

    Ok(NormalizedEvidence {
        status,

        accepted_at,

        fills,

        terminal,
    })
}

fn reconcile_checked(
    paper: &mut PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    wire_client_id: u64,
    approval_id: &str,
    clock: ReportClock,
) -> Result<ReconciliationReceipt> {
    let approval = paper.approval(approval_id)?.ok_or(Error::UnknownApproval)?;

    let intent = &approval.admission.intent;

    let evidence = normalize_evidence(registry, reports, wire_client_id, intent, clock)?;

    if evidence.status != OrderStatus::Created {
        let consumed_at = approval.consumed_at.ok_or(Error::InvalidEvidence(
            "venue disposition before risk consumption",
        ))?;

        if evidence.accepted_at.is_some_and(|at| at < consumed_at) {
            return Err(Error::InvalidEvidence(
                "acceptance predates risk consumption",
            ));
        }
    }

    // Verify that the recovered execution history
    // contains the entire already booked prefix.
    //
    // This prevents an older or conflicting report
    // journal from silently replacing booked evidence.
    let recorded = paper.recorded_fills(&intent.order.client_order_id)?;

    if !evidence.fills.starts_with(&recorded) {
        return Err(Error::EvidenceRegression);
    }

    if let Some(terminal) = &approval.terminal
        && (evidence.terminal.as_ref() != Some(terminal) || evidence.fills.len() != recorded.len())
    {
        return Err(Error::EvidenceRegression);
    }

    let before = paper.last_sequence();

    let observed_fills = evidence.fills.len();

    // Each application is independently durable.
    // A crash between fills is recovered by replaying
    // the same complete normalized history.
    for fill in evidence.fills {
        paper.apply_fill(fill)?;
    }

    let terminal_reconciled = evidence.terminal.is_some();

    if let Some(terminal) = evidence.terminal {
        paper.reconcile_terminal(terminal)?;
    }

    let status = paper.status()?;

    let newly_committed_records = status
        .last_sequence
        .checked_sub(before)
        .ok_or(Error::ArithmeticOverflow)?;

    Ok(ReconciliationReceipt {
        observed_fills,

        newly_committed_records,

        terminal_reconciled,

        status,
    })
}

/// Reconcile one registered order against the durable
/// risk approval and accounting journal.
///
/// Inconsistent external evidence establishes a
/// durable reconciliation halt before the error is
/// returned, provided the journal remains writable.
pub fn reconcile_registered(
    paper: &mut PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    wire_client_id: u64,
    approval_id: &str,
    clock: ReportClock,
) -> Result<ReconciliationReceipt> {
    let result = reconcile_checked(paper, registry, reports, wire_client_id, approval_id, clock);

    if result.is_err() {
        paper.require_reconciliation(HaltReason::FillRejected)?;
    }

    result
}

#[test]
fn history_survives_epoch_changes_without_authorizing_them() {
    let a = "managed-v1-00000000000000000000000000000001";
    let b = "managed-v1-00000000000000000000000000000002";
    assert_eq!(namespace(a, 1).unwrap(), namespace(a, 2).unwrap());
    assert_ne!(namespace(a, 1).unwrap(), namespace(b, 1).unwrap());
    assert_eq!(namespace("dirac-lab-run-1", 99).unwrap(), "99");
    for bad in [
        "managed-v1-",
        "managed-v1-00000000000000000000000000000000",
        "managed-v1-fffffffffffffffffffffffffffffffA",
    ] {
        assert!(namespace(bad, 1).is_err());
    }
}

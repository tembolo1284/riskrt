//! No transport or send plan is passed to the second decision.
use crate::{check, model::*, next_order::register_next, store::ClientStore, trade};
use pauli_core::lifecycle::OrderStatus;
use pauli_planck::ReconciledBook;
use riskrt_crypto::{
    Reject,
    approval::TerminalOutcome,
    ledger::{LedgerTerminalEvidence, durable::paper::PaperError},
};
use riskrt_planck::{IntegrationError, dirac::DiracError, gate::unix_millis, verify_intent};
use serde_json::{Value, json};

pub fn decide(c: &mut ClientStore, case: &Case, first: &Day, next: &Day) -> LabResult<Value> {
    let before = c.paper.status()?;
    let old = c
        .paper
        .approval(&first.p.approval_id())?
        .ok_or("missing sequence 2")?;
    check(
        old.is_terminal() && before.ledger.is_idle() && before.approval_count == 1,
        "first order unresolved",
    )?;
    let wire = register_next(c, &next.p)?;
    let request = next.request(c, wire)?;
    let id = next.p.approval_id();
    c.claims.ensure_healthy()?;
    check(
        wire == 2
            && c.claims.len() == 1
            && !c.claims.is_claimed(wire)
            && id != first.p.approval_id()
            && request != first.request(c, 1)?,
        "sequence 7 identity",
    )?;
    let result = trade::review(c, next, wire, unix_millis()? / 1000)?;
    let mut report = json!({"proposal":next.p.proposal_id(),"origin":next.p.origin_id(),
        "request":request,"wire":wire,"sent":false});
    if case.cash_cents == 1000 {
        check(
            matches!(
                result,
                Err(DiracError::Integration(IntegrationError::Paper(
                    PaperError::Risk(Reject::InsufficientUsd)
                )))
            ) && c.paper.status()? == before
                && c.paper.approval(&id)?.is_none(),
            "expected exact InsufficientUsd refusal",
        )?;
        report["decision"] = json!("InsufficientUsd");
    } else {
        let admission = result?;
        let a = c.paper.approval(&id)?.ok_or("missing second approval")?;
        let state = c.paper.status()?;
        let hold = admission.reservation.hold;
        let order = &admission.intent.order;
        let book = ReconciledBook::rebuild(&c.registry, &c.reports)?;
        verify_intent(&book, wire, &admission.intent, report_clock())?;
        check(
            a.is_reserved()
                && a.admission == admission
                && order.approval_id == id
                && book
                    .get(wire)
                    .is_some_and(|o| o.status() == OrderStatus::Created)
                && !c.claims.is_claimed(wire)
                && c.paper.recorded_fills(&order.client_order_id)?.is_empty()
                && order.fingerprint != old.admission.intent.order.fingerprint
                && admission.reservation.version > old.admission.reservation.version
                && state.ledger.active_order_id.as_deref() == Some(next.p.client_order_id())
                && state.ledger.active_hold == Some(hold)
                && hold.held_usd_atoms == MAKER_INITIAL_HOLD
                && state.ledger.cash_usd_atoms == before.ledger.cash_usd_atoms
                && Some(state.ledger.available_usd_atoms)
                    == before
                        .ledger
                        .available_usd_atoms
                        .checked_sub(MAKER_INITIAL_HOLD),
            "unsafe sequence 7 release",
        )?;
        let evidence = LedgerTerminalEvidence {
            scope: order.scope.clone(),
            client_order_id: order.client_order_id.clone(),
            fingerprint: order.fingerprint.clone(),
            terminal_id: format!("unsent:{}:{}", case.history, next.p.proposal_id()),
            outcome: TerminalOutcome::NotSubmitted,
            cumulative_filled_lots: 0,
            cumulative_quote_usd_atoms: 0,
            cumulative_fee_usd_atoms: 0,
            terminal_at: unix_millis()? / 1000,
        };
        let release = c.paper.reconcile_terminal(evidence.clone())?;
        let released = c.paper.status()?;
        check(
            release.released_hold == hold
                && c.paper.reconcile_terminal(evidence)? == release
                && c.paper.status()? == released
                && Some(released.last_sequence) == state.last_sequence.checked_add(1),
            "release not idempotent",
        )?;
        report["decision"] = json!("NotSubmitted");
        report["approval"] = json!(id);
        report["risk_fingerprint"] = json!(order.fingerprint);
        report["reservation_version"] = json!(admission.reservation.version);
        report["held"] = json!(hold.held_usd_atoms.to_string());
        report["free_reserved"] = json!(state.ledger.available_usd_atoms.to_string());
        report["release"] = json!(release.terminal_id);
    }
    let after = c.paper.status()?;
    let l = after.ledger;
    check(
        l.is_idle()
            && l.active_hold.is_none()
            && l.held_usd_atoms == 0
            && !l.reconciliation_required
            && after.halt_reason.is_none()
            && l.cash_usd_atoms == before.ledger.cash_usd_atoms
            && l.available_usd_atoms == l.cash_usd_atoms
            && l.assets == before.ledger.assets
            && c.claims.len() == 1
            && !c.claims.is_claimed(wire),
        "sequence 7 changed settled funds or created a claim",
    )?;
    report["free_final"] = json!(l.available_usd_atoms.to_string());
    Ok(report)
}

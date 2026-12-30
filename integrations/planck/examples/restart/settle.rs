//! Validate both sides completely before posting either terminal.
use crate::{audit, check, evidence, model::*, store::ClientStore};
use pauli_planck::{
    OrderRegistry, PaperWriteOutcome, ReconciledBook, ReportJournal, continuation::Resume,
};
use planck_wire::{CancelReason, VenueMessage as M};
use riskrt_crypto::{Asset, approval::TerminalOutcome, ledger::LedgerTerminalEvidence};
use riskrt_planck::{OrderCorrelation, bind_intent, normalize_evidence};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn prepare(
    dir: &Path,
    c: &ClientStore,
    role: Role<'_>,
    proof: &Resume,
) -> LabResult<(LedgerTerminalEvidence, Vec<M>)> {
    role.verify(c)?;
    proof.verify_observed_floor(&c.ids)?;
    let path = dir.join(role.directory());
    let reports = ReportJournal::recover(&path.join("resume.reports"), &c.ids)?;
    let registry = OrderRegistry::recover(&path.join("resume.orders"), &c.ids, &reports)?;
    proof.compare(&c.reports, &reports)?;
    let a = c
        .paper
        .approval(&role.approval_id())?
        .ok_or("unknown approval")?;
    let intent = &a.admission.intent;
    let o = &intent.order;
    let before = normalize_evidence(&c.registry, &c.reports, 1, intent, report_clock())?;
    let old = c.paper.recorded_fills(role.client_order_id())?;
    let s = c.paper.status()?;
    check(
        s.halt_reason.is_none()
            && !s.ledger.reconciliation_required
            && s.approval_count == 1
            && c.claims.len() == 1
            && c.claims.write_outcome(1) == Some(PaperWriteOutcome::WriteCompleted)
            && a.consumed_at.is_some()
            && c.registry.len() == 1
            && registry.bindings() == c.registry.bindings()
            && old.len() == 1
            && before.fills == old
            && old[0].lots == 4000
            && old[0].quote_usd_atoms == TRADE_QUOTE
            && old[0].fee_usd_atoms == 0,
        "prior posting mismatch",
    )?;

    let book = ReconciledBook::rebuild(&registry, &reports)?;
    let rebound = bind_intent(
        &book,
        1,
        OrderCorrelation {
            approval_id: o.approval_id.clone(),
            proposal_id: intent.proposal_id.clone(),
            leg_id: intent.leg_id.clone(),
            requested_expires_at: intent.requested_expires_at,
            max_fee_usd_atoms: o.max_fee_usd_atoms,
            clock: report_clock(),
        },
    )?;
    let mut expected = intent.clone();
    expected
        .order
        .fingerprint
        .clone_from(&rebound.order.fingerprint);
    check(
        rebound == expected && rebound.order.fingerprint != o.fingerprint,
        "registration drift",
    )?;
    let mut evidence = normalize_evidence(&registry, &reports, 1, &rebound, report_clock())?;
    // Historical accounting belongs to the consumed approval. Never change its identity.
    for fill in &mut evidence.fills {
        fill.fingerprint.clone_from(&o.fingerprint);
    }
    let mut t = evidence.terminal.take().ok_or("no terminal")?;
    t.fingerprint.clone_from(&o.fingerprint);
    let buyer = role.client_id().get() == 7;
    let new_cancel = buyer && proof.open;
    check(
        evidence.fills == old
            && before.accepted_at == evidence.accepted_at
            && t.cumulative_filled_lots == 4000
            && t.cumulative_quote_usd_atoms == TRADE_QUOTE
            && t.cumulative_fee_usd_atoms == 0
            && t.outcome
                == if buyer {
                    TerminalOutcome::Cancelled
                } else {
                    TerminalOutcome::Filled
                }
            && if new_cancel {
                before.terminal.is_none()
            } else {
                before.terminal.as_ref() == Some(&t)
            },
        "conflicting execution history",
    )?;
    if let Some(booked) = a.terminal {
        check(booked == t && s.ledger.is_idle(), "terminal conflict")?;
    } else {
        check(
            new_cancel
                && s.ledger.held_usd_atoms == MAKER_PARTIAL_HOLD
                && s.ledger
                    .active_hold
                    .is_some_and(|h| h.remaining_lots == 6000)
                && s.ledger.cash_usd_atoms == role.0.cash() - TRADE_QUOTE,
            "missing or invalid partial hold",
        )?;
    }
    Ok((t, reports.reports().iter().map(|x| x.message).collect()))
}

pub fn reconcile(
    dir: &Path,
    case: &Case,
    day: &Day,
    proof: &Resume,
    interrupt: bool,
) -> LabResult<Value> {
    let [buyer, seller] = case.roles(day);
    let mut b = ClientStore::recover(dir, buyer)?;
    let mut s = ClientStore::recover(dir, seller)?;
    let (bt, bm) = prepare(dir, &b, buyer, proof)?;
    let (st, sm) = prepare(dir, &s, seller, proof)?;
    let (last, prefix) = bm.split_last().ok_or("missing cancel")?;
    let matched = evidence::verify_match(prefix, &sm)?;
    let M::Canceled(cancel) = last else {
        return Err("missing cancellation".into());
    };
    check(
        cancel.order_id == matched.maker_order_id
            && cancel.qty == 6000
            && cancel.timestamp >= matched.timestamp_ns
            && s.cancels.is_empty(),
        "wrong cancel",
    )?;
    if proof.open {
        check(
            cancel.reason == CancelReason::Disconnected && b.cancels.is_empty(),
            "recovery cannot claim a client cancel",
        )?;
    } else {
        let old: Value = serde_json::from_slice(&fs::read(dir.join("executed.json"))?)?;
        check(
            old == audit::receipt(case, day, &b, &s)?,
            "original receipt mismatch",
        )?;
    }
    let n = b.paper.last_sequence();
    let m = s.paper.last_sequence();
    let first = b
        .paper
        .approval(&buyer.approval_id())?
        .ok_or("missing approval")?
        .terminal
        .is_none();
    let terminal = b.paper.reconcile_terminal(bt.clone())?;
    if interrupt {
        std::process::exit(75);
    }
    check(
        b.paper.reconcile_terminal(bt.clone())? == terminal
            && b.paper.last_sequence() == n.checked_add(u64::from(first)).ok_or("overflow")?,
        "duplicate terminal posting",
    )?;
    s.paper.reconcile_terminal(st.clone())?;
    let buy = b.paper.status()?.ledger;
    let sell = s.paper.status()?.ledger;
    let cash = case.cash() - TRADE_QUOTE;
    check(
        s.paper.last_sequence() == m
            && buy.is_idle()
            && sell.is_idle()
            && buy.held_usd_atoms == 0
            && sell.held_usd_atoms == 0
            && buy.cash_usd_atoms == cash
            && buy.available_usd_atoms == cash
            && sell.cash_usd_atoms == INITIAL_CASH + TRADE_QUOTE
            && sell.available_usd_atoms == sell.cash_usd_atoms,
        "cash conservation",
    )?;
    for (ledger, qty) in [(&buy, 4000), (&sell, 0)] {
        let btc = ledger.asset(Asset::Btc).ok_or("missing BTC")?;
        check(
            btc.position_atoms == qty && btc.available_atoms == qty && btc.held_atoms == 0,
            "inventory conservation",
        )?;
    }
    Ok(
        json!({"history":case.history,"buyer":bt.terminal_id,"seller":st.terminal_id,
        "match":matched.match_id,"order":matched.maker_order_id,"canceled":cancel.qty,
        "filled":matched.quantity,"recovery_cancel":proof.open,"cash":cash.to_string(),
        "seller_cash":sell.cash_usd_atoms.to_string(),"held":"0","buyer_btc":4000,
        "seller_btc":0,"sequences":[b.paper.last_sequence(),s.paper.last_sequence()]}),
    )
}

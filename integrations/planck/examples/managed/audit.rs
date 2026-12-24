use crate::{
    check,
    evidence::{CompletedTrade, verify_completed},
    model::*,
    store::ClientStore,
};
use pauli_planck::{PaperWriteOutcome, inspect_cancel};
use riskrt_crypto::{Asset, approval::TerminalOutcome};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::Path,
};

pub fn write(root: &Path, name: &str, receipt: &Value) -> LabResult<()> {
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(root.join(name))?;
    writeln!(f, "{}", serde_json::to_string_pretty(receipt)?)?;
    f.sync_all()?;
    File::open(root)?.sync_all()?;
    Ok(())
}

fn side(c: &ClientStore, role: Role<'_>, trade: CompletedTrade) -> LabResult<Value> {
    role.verify(c)?;
    c.claims.ensure_healthy()?;
    c.cancels.ensure_healthy()?;
    let s = c.paper.status()?;
    let l = &s.ledger;
    let btc = l.asset(Asset::Btc).ok_or("missing BTC position")?;
    let a = c
        .paper
        .approval(&role.approval_id())?
        .ok_or("missing approval")?;
    let t = a.terminal.as_ref().ok_or("missing terminal")?;
    let intent = &a.admission.intent;
    let fills = c.paper.recorded_fills(role.client_order_id())?;
    let [f] = fills.as_slice() else {
        return Err("expected exactly one fill".into());
    };
    let m = trade.matched;
    let (cash, qty, order, outcome, label, time) = match role.1 {
        crate::base::Role::Maker(_) => (
            role.0.cash() - TRADE_QUOTE,
            4000,
            m.maker_order_id,
            TerminalOutcome::Cancelled,
            "cancelled",
            trade.canceled_at_ns,
        ),
        crate::base::Role::Taker => (
            INITIAL_CASH + TRADE_QUOTE,
            0,
            m.taker_order_id,
            TerminalOutcome::Filled,
            "filled",
            m.timestamp_ns,
        ),
    };
    let prefix = format!("planck:h{}:{}:{order}:", role.0.history, role.client_id());
    check(
        s.halt_reason.is_none()
            && !l.reconciliation_required
            && l.is_idle()
            && l.active_hold.is_none()
            && l.cash_usd_atoms == cash
            && l.available_usd_atoms == cash
            && l.held_usd_atoms == 0
            && btc.position_atoms == qty
            && btc.available_atoms == qty
            && btc.held_atoms == 0
            && a.consumed_at.is_some()
            && c.claims.len() == 1
            && c.claims.write_outcome(WIRE_ID) == Some(PaperWriteOutcome::WriteCompleted)
            && f.execution_id == format!("{prefix}{}", m.match_id)
            && f.lots == 4000
            && f.quote_usd_atoms == TRADE_QUOTE
            && f.fee_usd_atoms == 0
            && f.executed_at == report_clock().unix_seconds(m.timestamp_ns)?
            && t.terminal_id == format!("{prefix}{label}")
            && t.outcome == outcome
            && t.cumulative_filled_lots == 4000
            && t.cumulative_quote_usd_atoms == TRADE_QUOTE
            && t.cumulative_fee_usd_atoms == 0
            && t.terminal_at == report_clock().unix_seconds(time)?,
        "terminal ledger mismatch",
    )?;
    Ok(
        json!({"account":l.scope.account_id,"instance":c.ids.scope().instance_id(),
        "approval":role.approval_id(),"risk_fingerprint":intent.order.fingerprint,
        "client_order":intent.order.client_order_id,"reservation_version":a.admission.reservation.version,
        "reserved_usd":a.admission.reservation.hold.held_usd_atoms.to_string(),
        "reserved_btc":a.admission.reservation.hold.held_base_atoms.to_string(),
        "wire":WIRE_ID,"send_claims":c.claims.len(),"venue_order":order,"execution":f.execution_id,
        "terminal":t.terminal_id,"cash":cash.to_string(),"btc":qty,"held":l.held_usd_atoms.to_string(),
        "held_btc":btc.held_atoms.to_string(),"reports":c.reports.reports().len(),"journal":s.last_sequence}),
    )
}

pub fn receipt(case: &Case, day: &Day, buy: &ClientStore, sell: &ClientStore) -> LabResult<Value> {
    let t = verify_completed(&buy.messages(), &sell.messages())?;
    let cancel = inspect_cancel(
        &buy.cancels,
        &buy.claims,
        &buy.registry,
        &buy.reports,
        t.matched.maker_order_id,
    )?;
    check(
        cancel.cancellation_confirmed()
            && cancel.order_is_terminal()
            && cancel.open_lots == Some(0)
            && cancel.cancelled_lots == 6000
            && cancel.local_write_outcome == Some(PaperWriteOutcome::WriteCompleted)
            && buy.cancels.len() == 1
            && sell.cancels.is_empty(),
        "bad cancellation",
    )?;
    let a = buy.paper.status()?.ledger;
    let b = sell.paper.status()?.ledger;
    check(
        a.cash_usd_atoms.checked_add(b.cash_usd_atoms) == Some(case.cash() + INITIAL_CASH)
            && a.asset(Asset::Btc)
                .ok_or("buyer BTC")?
                .position_atoms
                .checked_add(b.asset(Asset::Btc).ok_or("seller BTC")?.position_atoms)
                == Some(4000),
        "conservation failed",
    )?;
    let req = day.request(buy, 1)?;
    let buyer = side(buy, case.roles(day)[0], t)?;
    check(
        buyer["risk_fingerprint"] != req && req != day.p.proposal_id(),
        "fingerprint collision",
    )?;
    Ok(
        json!({"history":case.history,"generation":case.generation,"epoch":case.epoch,
        "proposal":day.p.proposal_id(),"origin":day.p.origin_id(),"request":req,
        "filled":t.matched.quantity,"canceled":t.canceled_lots,"ticks":t.matched.price_ticks,
        "match":t.matched.match_id,"buyer":buyer,"seller":side(sell,case.roles(day)[1],t)?,
        "quote":TRADE_QUOTE.to_string(),"cash_conserved":true,"inventory_conserved":true}),
    )
}

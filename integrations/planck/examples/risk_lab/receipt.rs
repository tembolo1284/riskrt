//! Cross-portfolio accounting and recovery receipt.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use pauli_planck::{PaperWriteOutcome, inspect_cancel};

use riskrt_crypto::Asset;

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::ledger::durable::paper::PaperStatus;

use super::evidence::{CompletedTrade, verify_completed};

use super::input::invalid;

use super::model::{
    CANCEL_LOTS, INITIAL_CASH, LabResult, Role, TAKER_LOTS, TRADE_QUOTE, WIRE_ID, report_clock,
};

use super::store::ClientStore;

fn verify_portfolio(
    store: &ClientStore,
    role: Role,
    trade: CompletedTrade,
) -> LabResult<PaperStatus> {
    let status = store.paper.status()?;

    let approval = store
        .paper
        .approval(role.approval_id())?
        .ok_or_else(|| invalid("missing terminal risk approval"))?;

    if !approval.is_terminal()
        || approval.consumed_at.is_none()
        || status.approval_count != 1
        || status.halt_reason.is_some()
        || status.ledger.reconciliation_required
        || !status.ledger.is_idle()
        || status.ledger.active_hold.is_some()
        || status.ledger.held_usd_atoms != 0
    {
        return Err(invalid("portfolio is not cleanly reconciled").into());
    }

    let terminal = approval
        .terminal
        .as_ref()
        .ok_or_else(|| invalid("missing risk terminal evidence"))?;

    let expected_outcome = match role {
        Role::Maker => TerminalOutcome::Cancelled,

        Role::Taker => TerminalOutcome::Filled,
    };

    if terminal.outcome != expected_outcome
        || terminal.cumulative_filled_lots != u64::from(TAKER_LOTS)
        || terminal.cumulative_quote_usd_atoms != TRADE_QUOTE
        || terminal.cumulative_fee_usd_atoms != 0
    {
        return Err(invalid("unexpected terminal accounting evidence").into());
    }

    let expected_timestamp = match role {
        Role::Maker => trade.canceled_at_ns,

        Role::Taker => trade.matched.timestamp_ns,
    };

    if terminal.terminal_at != report_clock().unix_seconds(expected_timestamp)? {
        return Err(invalid("terminal timestamp conversion mismatch").into());
    }

    let fills = store
        .paper
        .recorded_fills(&approval.admission.intent.order.client_order_id)?;

    let [fill] = fills.as_slice() else {
        return Err(invalid("expected exactly one durable risk fill").into());
    };

    if fill.lots != u64::from(TAKER_LOTS)
        || fill.quote_usd_atoms != TRADE_QUOTE
        || fill.fee_usd_atoms != 0
        || fill.executed_at != report_clock().unix_seconds(trade.matched.timestamp_ns)?
    {
        return Err(invalid("unexpected durable risk fill").into());
    }

    let asset = status
        .ledger
        .asset(Asset::Btc)
        .ok_or_else(|| invalid("missing BTC accounting state"))?;

    if status.ledger.cash_usd_atoms != role.expected_cash()
        || status.ledger.available_usd_atoms != role.expected_cash()
        || asset.position_atoms != role.expected_inventory()
        || asset.available_atoms != role.expected_inventory()
        || asset.held_atoms != 0
    {
        return Err(invalid("unexpected terminal portfolio balances").into());
    }

    if !store.claims.is_claimed(WIRE_ID)
        || store.claims.write_outcome(WIRE_ID) != Some(PaperWriteOutcome::WriteCompleted)
    {
        return Err(invalid("missing durable submission outcome").into());
    }

    Ok(status)
}

/// Derive the completed experiment receipt from the
/// actual report and risk journal state, not from an
/// earlier receipt supplied by the caller.
pub fn completed_receipt(maker: &ClientStore, taker: &ClientStore) -> LabResult<String> {
    let maker_epoch = maker.reports.checkpoint().epoch();

    let taker_epoch = taker.reports.checkpoint().epoch();

    if maker_epoch != taker_epoch {
        return Err(invalid("venue epochs disagree").into());
    }

    let trade = verify_completed(&maker.messages(), &taker.messages())?;

    let maker_status = verify_portfolio(maker, Role::Maker, trade)?;

    let taker_status = verify_portfolio(taker, Role::Taker, trade)?;

    let cancellation = inspect_cancel(
        &maker.cancels,
        &maker.claims,
        &maker.registry,
        &maker.reports,
        trade.matched.maker_order_id,
    )?;

    if !cancellation.order_is_terminal()
        || !cancellation.cancellation_confirmed()
        || cancellation.wire_client_id != WIRE_ID
        || cancellation.filled_lots != u64::from(TAKER_LOTS)
        || cancellation.cancelled_lots != u64::from(CANCEL_LOTS)
        || cancellation.open_lots != Some(0)
        || cancellation.local_write_outcome != Some(PaperWriteOutcome::WriteCompleted)
        || !taker.cancels.is_empty()
    {
        return Err(invalid("cancellation evidence mismatch").into());
    }

    let combined_cash = maker_status
        .ledger
        .cash_usd_atoms
        .checked_add(taker_status.ledger.cash_usd_atoms)
        .ok_or_else(|| invalid("cash conservation overflow"))?;

    let maker_inventory = maker_status
        .ledger
        .asset(Asset::Btc)
        .ok_or_else(|| invalid("missing maker inventory"))?
        .position_atoms;

    let taker_inventory = taker_status
        .ledger
        .asset(Asset::Btc)
        .ok_or_else(|| invalid("missing taker inventory"))?
        .position_atoms;

    let combined_inventory = maker_inventory
        .checked_add(taker_inventory)
        .ok_or_else(|| invalid("inventory conservation overflow"))?;

    if combined_cash != 2 * INITIAL_CASH || combined_inventory != u128::from(TAKER_LOTS) {
        return Err(invalid("cross-portfolio conservation failed").into());
    }

    Ok(format!(
        concat!(
            "mode=actual-planck-paper-risk\n",
            "epoch={}\n",
            "maker_order_id={}\n",
            "taker_order_id={}\n",
            "match_id={}\n",
            "price_ticks={}\n",
            "filled_lots={}\n",
            "canceled_lots={}\n",
            "trade_timestamp_ns={}\n",
            "cancel_timestamp_ns={}\n",
            "maker_cash_atoms={}\n",
            "taker_cash_atoms={}\n",
            "maker_btc_atoms={}\n",
            "taker_btc_atoms={}\n",
            "combined_cash_atoms={}\n",
            "combined_btc_atoms={}\n",
            "maker_risk_sequence={}\n",
            "taker_risk_sequence={}\n",
            "maker_next_report={}\n",
            "taker_next_report={}\n",
            "cash_conservation=true\n",
            "inventory_conservation=true\n",
            "active_reservations=0\n",
            "live_trading=false\n",
        ),
        maker_epoch,
        trade.matched.maker_order_id,
        trade.matched.taker_order_id,
        trade.matched.match_id,
        trade.matched.price_ticks,
        trade.matched.quantity,
        trade.canceled_lots,
        trade.matched.timestamp_ns,
        trade.canceled_at_ns,
        maker_status.ledger.cash_usd_atoms,
        taker_status.ledger.cash_usd_atoms,
        maker_inventory,
        taker_inventory,
        combined_cash,
        combined_inventory,
        maker_status.last_sequence,
        taker_status.last_sequence,
        maker.reports.checkpoint().next_report(),
        taker.reports.checkpoint().next_report(),
    ))
}

pub fn write_receipt(root: &Path, filename: &str, receipt: &str) -> LabResult<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join(filename))?;

    file.write_all(receipt.as_bytes())?;

    file.sync_all()?;

    // Synchronize the containing directory on Linux/WSL.
    File::open(root)?.sync_all()?;

    Ok(())
}

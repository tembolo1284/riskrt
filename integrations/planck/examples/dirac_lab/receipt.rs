//! Deterministic cross-project audit receipt.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use pauli_planck::{
    PaperWriteOutcome,
    inspect_cancel,
};

use riskrt_crypto::Asset;

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_planck::dirac::DayProposal;

use serde_json::{Value, json};

use super::evidence::{
    CompletedTrade,
    verify_completed,
};

use super::input::invalid;

use super::model::{
    CANCEL_LOTS,
    INITIAL_CASH,
    LabResult,
    Role,
    TAKER_LOTS,
    TRADE_QUOTE,
    WIRE_ID,
    report_clock,
};

use super::store::ClientStore;

fn portfolio_receipt(
    store: &ClientStore,
    role: Role<'_>,
    trade: CompletedTrade,
) -> LabResult<Value> {
    let status = store.paper.status()?;

    let approval_id =
        role.approval_id();

    let approval = store
        .paper
        .approval(&approval_id)?
        .ok_or_else(|| {
            invalid(
                "missing historical approval",
            )
        })?;

    let terminal = approval
        .terminal
        .as_ref()
        .ok_or_else(|| {
            invalid(
                "missing terminal evidence",
            )
        })?;

    let consumed_at = approval
        .consumed_at
        .ok_or_else(|| {
            invalid(
                "approval was not consumed",
            )
        })?;

    let (
        expected_cash,
        expected_btc,
        outcome,
        terminal_ns,
    ) = match role {
        Role::Maker(_) => (
            INITIAL_CASH - TRADE_QUOTE,

            u128::from(TAKER_LOTS),

            TerminalOutcome::Cancelled,

            trade.canceled_at_ns,
        ),

        Role::Taker => (
            INITIAL_CASH + TRADE_QUOTE,

            0,

            TerminalOutcome::Filled,

            trade.matched.timestamp_ns,
        ),
    };

    let asset = status
        .ledger
        .asset(Asset::Btc)
        .ok_or_else(|| {
            invalid(
                "missing BTC position",
            )
        })?;

    if status.halt_reason.is_some()
        || status.ledger.reconciliation_required
        || !status.ledger.is_idle()
        || status.ledger.active_hold.is_some()
        || status.ledger.held_usd_atoms != 0
        || status.ledger.cash_usd_atoms
            != expected_cash
        || status.ledger.available_usd_atoms
            != expected_cash
        || asset.position_atoms != expected_btc
        || asset.held_atoms != 0
        || terminal.outcome != outcome
        || terminal.cumulative_filled_lots
            != u64::from(TAKER_LOTS)
        || terminal.cumulative_quote_usd_atoms
            != TRADE_QUOTE
        || terminal.cumulative_fee_usd_atoms != 0
        || terminal.terminal_at
            != report_clock().unix_seconds(
                terminal_ns,
            )?
    {
        return Err(
            invalid(
                "terminal accounting mismatch",
            )
            .into(),
        );
    }

    let fills = store.paper.recorded_fills(
        &approval.admission.intent.order
            .client_order_id,
    )?;

    let [fill] = fills.as_slice()
    else {
        return Err(
            invalid(
                "expected one durable execution",
            )
            .into(),
        );
    };

    if fill.lots != u64::from(TAKER_LOTS)
        || fill.quote_usd_atoms != TRADE_QUOTE
        || fill.fee_usd_atoms != 0
        || fill.executed_at
            != report_clock().unix_seconds(
                trade.matched.timestamp_ns,
            )?
        || store.claims.write_outcome(WIRE_ID)
            != Some(PaperWriteOutcome::WriteCompleted)
    {
        return Err(
            invalid(
                "fill or submission mismatch",
            )
            .into(),
        );
    }

    let admission = &approval.admission;

    Ok(json!({
        "approval_id": approval_id,

        "proposal_id":
            admission.intent.proposal_id,

        "client_order_id":
            admission.intent.order.client_order_id,

        "risk_fingerprint":
            admission.intent.order.fingerprint,

        "policy_version":
            admission.assessment.policy_version,

        "snapshot_version":
            admission.assessment.snapshot_version,

        "risk_decision": "approved",

        "risk_reason":
            "configured limits and reservation checks passed",

        "reservation_version":
            admission.reservation.version,

        "original_held_usd_atoms":
            admission.reservation.hold
                .held_usd_atoms
                .to_string(),

        "consumed_at":
            consumed_at,

        "execution_id":
            fill.execution_id,

        "terminal_id":
            terminal.terminal_id,

        "terminal_outcome":
            format!("{:?}", terminal.outcome),

        "filled_lots":
            fill.lots,

        "fill_quote_usd_atoms":
            fill.quote_usd_atoms.to_string(),

        "cash_usd_atoms":
            status.ledger.cash_usd_atoms
                .to_string(),

        "btc_atoms":
            asset.position_atoms.to_string(),

        "held_usd_atoms":
            status.ledger.held_usd_atoms
                .to_string(),

        "held_btc_atoms":
            asset.held_atoms.to_string(),

        "risk_journal_sequence":
            status.last_sequence,

        "next_venue_report":
            store.reports.checkpoint()
                .next_report().get(),
    }))
}

pub fn completed_receipt(
    maker: &ClientStore,
    taker: &ClientStore,
    proposal: &DayProposal,
) -> LabResult<Value> {
    if maker.reports.checkpoint().epoch()
        != taker.reports.checkpoint().epoch()
    {
        return Err(
            invalid(
                "venue epoch mismatch",
            )
            .into(),
        );
    }

    let trade = verify_completed(
        &maker.messages(),
        &taker.messages(),
    )?;

    let cancellation = inspect_cancel(
        &maker.cancels,
        &maker.claims,
        &maker.registry,
        &maker.reports,
        trade.matched.maker_order_id,
    )?;

    if !cancellation.cancellation_confirmed()
        || !cancellation.order_is_terminal()
        || cancellation.cancelled_lots
            != u64::from(CANCEL_LOTS)
        || cancellation.open_lots != Some(0)
        || cancellation.local_write_outcome
            != Some(PaperWriteOutcome::WriteCompleted)
    {
        return Err(
            invalid(
                "cancellation evidence mismatch",
            )
            .into(),
        );
    }

    let maker_status = maker.paper.status()?;

    let taker_status = taker.paper.status()?;

    let combined_cash = maker_status
        .ledger
        .cash_usd_atoms
        .checked_add(
            taker_status.ledger.cash_usd_atoms,
        )
        .ok_or_else(|| {
            invalid("cash overflow")
        })?;

    let maker_btc = maker_status
        .ledger
        .asset(Asset::Btc)
        .ok_or_else(|| {
            invalid("missing maker BTC")
        })?
        .position_atoms;

    let taker_btc = taker_status
        .ledger
        .asset(Asset::Btc)
        .ok_or_else(|| {
            invalid("missing taker BTC")
        })?
        .position_atoms;

    let combined_btc = maker_btc
        .checked_add(taker_btc)
        .ok_or_else(|| {
            invalid("inventory overflow")
        })?;

    if combined_cash != 2 * INITIAL_CASH
        || combined_btc != u128::from(TAKER_LOTS)
    {
        return Err(
            invalid(
                "cross-portfolio conservation failure",
            )
            .into(),
        );
    }

    Ok(json!({
        "mode": "dirac-riskrt-planck-paper",

        "origin_proposal_id":
            proposal.origin_id(),

        "day_proposal_id":
            proposal.proposal_id(),

        "source_sequence":
            proposal.sequence(),

        "instruction":
            "day-limit",

        "research_reproduction":
            true,

        "venue_epoch":
            maker.reports.checkpoint()
                .epoch().get(),

        "maker_order_id":
            trade.matched.maker_order_id,

        "taker_order_id":
            trade.matched.taker_order_id,

        "match_id":
            trade.matched.match_id,

        "filled_lots":
            trade.matched.quantity,

        "canceled_lots":
            trade.canceled_lots,

        "price_ticks":
            trade.matched.price_ticks,

        "maker":
            portfolio_receipt(
                maker,
                Role::Maker(proposal),
                trade,
            )?,

        "taker":
            portfolio_receipt(
                taker,
                Role::Taker,
                trade,
            )?,

        "cash_conservation":
            true,

        "inventory_conservation":
            true,

        "active_reservations":
            0,

        "live_trading":
            false,
    }))
}

pub fn write_json(
    path: &Path,
    value: &Value,
) -> LabResult<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;

    let text =
        serde_json::to_string_pretty(value)?;

    file.write_all(text.as_bytes())?;

    file.write_all(b"\n")?;

    file.sync_all()?;

    let parent = path
        .parent()
        .ok_or_else(|| {
            invalid("missing receipt directory")
        })?;

    File::open(parent)?.sync_all()?;

    Ok(())
}

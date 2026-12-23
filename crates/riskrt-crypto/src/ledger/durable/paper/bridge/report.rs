//! Deterministic JSON reporting.
//!
//! Financial amounts, quantities, sequence numbers, and
//! timestamps are represented as decimal strings.
//!
//! No conversion through IEEE floating-point values is
//! performed.

use std::fmt::{Display, Write};

use crate::approval::TerminalOutcome;

use crate::ledger::{LedgerEnvironment, LedgerHold, LedgerScope, OrderProgress};

use crate::ledger::durable::HaltReason;

use crate::ledger::durable::paper::{PaperAdmission, PaperError, PaperStatus};

use crate::{Side, Units};

use super::{BridgeError, BridgePayload, BridgeReply, PAPER_RESPONSE_SCHEMA};

fn quote(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);

    output.push('"');

    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),

            '\\' => output.push_str("\\\\"),

            '\n' => output.push_str("\\n"),

            '\r' => output.push_str("\\r"),

            '\t' => output.push_str("\\t"),

            other if other.is_control() => {
                write!(&mut output, "\\u{:04x}", u32::from(other),)
                    .expect("writing to String cannot fail");
            }

            other => output.push(other),
        }
    }

    output.push('"');

    output
}

fn integer(value: impl Display) -> String {
    quote(&value.to_string())
}

fn optional_integer(value: Option<u64>) -> String {
    value.map_or_else(|| "null".to_owned(), integer)
}

fn optional_string(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_owned(), quote)
}

fn scope(value: &LedgerScope) -> String {
    let environment = match value.environment {
        LedgerEnvironment::Paper => "paper",

        LedgerEnvironment::Live => "live",
    };

    format!(
        concat!(
            "{{",
            "\"environment\":{},",
            "\"venue\":{},",
            "\"account_id\":{},",
            "\"portfolio_id\":{}",
            "}}"
        ),
        quote(environment),
        quote(&value.venue),
        quote(&value.account_id),
        quote(&value.portfolio_id),
    )
}

fn units(value: Units) -> String {
    format!(
        concat!(
            "{{",
            "\"quantity_atoms\":{},",
            "\"quantity_scale\":{},",
            "\"price_atoms\":{},",
            "\"price_scale\":{}",
            "}}"
        ),
        integer(value.quantity_atoms),
        integer(value.quantity_scale),
        integer(value.price_atoms),
        integer(value.price_scale),
    )
}

fn hold(value: &LedgerHold) -> String {
    format!(
        concat!(
            "{{",
            "\"remaining_lots\":{},",
            "\"held_usd_atoms\":{},",
            "\"held_base_atoms\":{}",
            "}}"
        ),
        integer(value.remaining_lots),
        integer(value.held_usd_atoms),
        integer(value.held_base_atoms),
    )
}

fn progress(value: &OrderProgress) -> String {
    format!(
        concat!(
            "{{",
            "\"filled_lots\":{},",
            "\"cumulative_quote_usd_atoms\":{},",
            "\"cumulative_fee_usd_atoms\":{},",
            "\"hold\":{}",
            "}}"
        ),
        integer(value.filled_lots),
        integer(value.cumulative_quote_usd_atoms),
        integer(value.cumulative_fee_usd_atoms),
        hold(&value.hold),
    )
}

fn outcome(value: TerminalOutcome) -> &'static str {
    match value {
        TerminalOutcome::Filled => "filled",

        TerminalOutcome::Cancelled => "cancelled",

        TerminalOutcome::Rejected => "rejected",

        TerminalOutcome::Expired => "expired",

        TerminalOutcome::NotSubmitted => "not_submitted",
    }
}

fn halt_reason(value: Option<HaltReason>) -> String {
    let Some(reason) = value else {
        return "null".to_owned();
    };

    quote(match reason {
        HaltReason::ReservationConflict => "reservation_conflict",

        HaltReason::FillRejected => "fill_rejected",

        HaltReason::TerminalRejected => "terminal_rejected",
    })
}

fn admission(value: &PaperAdmission) -> String {
    let intent = &value.intent;

    let order = &intent.order;

    let assessment = &value.assessment;

    let side = match order.side {
        Side::Buy => "buy",

        Side::Sell => "sell",
    };

    format!(
        concat!(
            "{{",
            "\"scope\":{},",
            "\"approval_id\":{},",
            "\"client_order_id\":{},",
            "\"proposal_id\":{},",
            "\"leg_id\":{},",
            "\"fingerprint\":{},",
            "\"product\":{},",
            "\"side\":{},",
            "\"units\":{},",
            "\"lots\":{},",
            "\"limit_ticks\":{},",
            "\"max_fee_usd_atoms\":{},",
            "\"requested_expires_at\":{},",
            "\"expires_at\":{},",
            "\"assessed_at\":{},",
            "\"risk_valid_until\":{},",
            "\"policy_version\":{},",
            "\"snapshot_version\":{},",
            "\"limit_notional_cents\":{},",
            "\"conservative_order_cents\":{},",
            "\"required_usd_cents\":{},",
            "\"projected_position_lots\":{},",
            "\"projected_gross_cents\":{},",
            "\"reservation_version\":{},",
            "\"reservation\":{}",
            "}}"
        ),
        scope(&order.scope),
        quote(&order.approval_id),
        quote(&order.client_order_id),
        quote(&intent.proposal_id),
        quote(&intent.leg_id),
        quote(&order.fingerprint),
        quote(order.asset.product()),
        quote(side),
        units(order.units),
        integer(order.lots),
        integer(order.limit_ticks),
        integer(order.max_fee_usd_atoms),
        integer(intent.requested_expires_at),
        integer(value.expires_at),
        integer(assessment.assessed_at),
        integer(assessment.valid_until),
        integer(assessment.policy_version),
        integer(assessment.snapshot_version),
        integer(assessment.limit_notional_cents),
        integer(assessment.conservative_order_cents),
        integer(assessment.required_usd_cents),
        integer(assessment.projected_position_lots),
        integer(assessment.projected_gross_cents),
        integer(value.reservation.version),
        hold(&value.reservation.hold),
    )
}

fn portfolio(value: &PaperStatus) -> String {
    let ledger = &value.ledger;

    let assets = ledger
        .assets
        .iter()
        .map(|(asset, balance)| {
            format!(
                concat!(
                    "{{",
                    "\"product\":{},",
                    "\"units\":{},",
                    "\"position_atoms\":{},",
                    "\"held_atoms\":{},",
                    "\"available_atoms\":{},",
                    "\"risk_position_lots\":{},",
                    "\"risk_available_lots\":{}",
                    "}}"
                ),
                quote(asset.product()),
                units(balance.units),
                integer(balance.position_atoms),
                integer(balance.held_atoms),
                integer(balance.available_atoms),
                integer(balance.risk_position_lots),
                integer(balance.risk_available_lots),
            )
        })
        .collect::<Vec<_>>()
        .join(",");

    let active_hold = ledger
        .active_hold
        .as_ref()
        .map_or_else(|| "null".to_owned(), hold);

    format!(
        concat!(
            "{{",
            "\"scope\":{},",
            "\"accounting_version\":{},",
            "\"policy_version\":{},",
            "\"last_market_sequence\":{},",
            "\"last_event_at\":{},",
            "\"approval_count\":{},",
            "\"cash_usd_atoms\":{},",
            "\"held_usd_atoms\":{},",
            "\"available_usd_atoms\":{},",
            "\"risk_available_usd_cents\":{},",
            "\"active_order_id\":{},",
            "\"active_hold\":{},",
            "\"reconciliation_required\":{},",
            "\"halt_reason\":{},",
            "\"assets\":[{}]",
            "}}"
        ),
        scope(&ledger.scope),
        integer(ledger.version),
        integer(value.policy_version),
        integer(value.last_market_sequence),
        integer(value.last_event_at),
        integer(value.approval_count),
        integer(ledger.cash_usd_atoms),
        integer(ledger.held_usd_atoms),
        integer(ledger.available_usd_atoms),
        integer(ledger.risk_available_usd_cents),
        optional_string(ledger.active_order_id.as_deref(),),
        active_hold,
        ledger.reconciliation_required,
        halt_reason(value.halt_reason),
        assets,
    )
}

fn receipt(value: &BridgePayload) -> String {
    match value {
        BridgePayload::Created | BridgePayload::Status => "null".to_owned(),

        BridgePayload::Admitted(value) => admission(value),

        BridgePayload::Consumed(value) => {
            format!(
                concat!("{{", "\"consumed_at\":{},", "\"admission\":{}", "}}"),
                integer(value.consumed_at),
                admission(&value.admission),
            )
        }

        BridgePayload::FillApplied(value) => {
            format!(
                concat!(
                    "{{",
                    "\"accounting_version\":{},",
                    "\"client_order_id\":{},",
                    "\"execution_id\":{},",
                    "\"progress\":{},",
                    "\"cash_usd_atoms\":{},",
                    "\"position_atoms\":{}",
                    "}}"
                ),
                integer(value.version),
                quote(&value.client_order_id),
                quote(&value.execution_id),
                progress(&value.progress),
                integer(value.cash_usd_atoms),
                integer(value.position_atoms),
            )
        }

        BridgePayload::TerminalReconciled(value) => {
            format!(
                concat!(
                    "{{",
                    "\"accounting_version\":{},",
                    "\"client_order_id\":{},",
                    "\"terminal_id\":{},",
                    "\"outcome\":{},",
                    "\"progress\":{},",
                    "\"released_hold\":{},",
                    "\"cash_usd_atoms\":{},",
                    "\"position_atoms\":{}",
                    "}}"
                ),
                integer(value.version),
                quote(&value.client_order_id),
                quote(&value.terminal_id),
                quote(outcome(value.outcome)),
                progress(&value.progress),
                hold(&value.released_hold),
                integer(value.cash_usd_atoms),
                integer(value.position_atoms),
            )
        }

        BridgePayload::Approval(None) => "null".to_owned(),

        BridgePayload::Approval(Some(value)) => {
            let state = if value.is_terminal() {
                "terminal"
            } else if value.is_consumed() {
                "consumed"
            } else {
                "reserved"
            };

            let terminal = value.terminal.as_ref().map_or_else(
                || "null".to_owned(),
                |evidence| {
                    format!(
                        concat!(
                            "{{",
                            "\"terminal_id\":{},",
                            "\"outcome\":{},",
                            "\"terminal_at\":{}",
                            "}}"
                        ),
                        quote(&evidence.terminal_id),
                        quote(outcome(evidence.outcome)),
                        integer(evidence.terminal_at),
                    )
                },
            );

            format!(
                concat!(
                    "{{",
                    "\"state\":{},",
                    "\"admission\":{},",
                    "\"market_sequence\":{},",
                    "\"consumed_at\":{},",
                    "\"latest_fill_at\":{},",
                    "\"terminal\":{}",
                    "}}"
                ),
                quote(state),
                admission(&value.admission),
                integer(value.admitted_market.sequence),
                optional_integer(value.consumed_at),
                optional_integer(value.latest_fill_at),
                terminal,
            )
        }
    }
}

/// Render one successful command response.
pub fn render_reply(value: &BridgeReply) -> String {
    format!(
        concat!(
            "{{",
            "\"schema\":{},",
            "\"status\":\"ok\",",
            "\"action\":{},",
            "\"newly_committed\":{},",
            "\"journal_sequence\":{},",
            "\"portfolio\":{},",
            "\"receipt\":{}",
            "}}"
        ),
        quote(PAPER_RESPONSE_SCHEMA),
        quote(value.payload.action()),
        value.newly_committed,
        integer(value.status.last_sequence),
        portfolio(&value.status),
        receipt(&value.payload),
    )
}

fn error_code(error: &BridgeError) -> &'static str {
    match error {
        BridgeError::Protocol(_) => "invalid_request",

        BridgeError::Io(_) => "io_error",

        BridgeError::Framing(_) => "invalid_frame",

        BridgeError::Paper(error) => match error {
            PaperError::Durable(_) => "journal_error",

            PaperError::Risk(_) => "risk_rejected",

            PaperError::Ledger(_) => "accounting_rejected",

            PaperError::AlreadyConsumed => "already_consumed",

            PaperError::AlreadyTerminal => "already_terminal",

            PaperError::Expired => "approval_expired",

            PaperError::Halted => "reconciliation_required",

            PaperError::ScopeMismatch => "scope_mismatch",

            PaperError::IntentMismatch => "intent_mismatch",

            PaperError::UnknownApproval => "unknown_approval",

            PaperError::InvalidMarket => "invalid_market",

            PaperError::MarketRegression => "market_regression",

            PaperError::Busy => "portfolio_busy",

            _ => "paper_rejected",
        },
    }
}

/// An error does not establish that no durable event
/// was written. In particular, an evidence rejection may
/// have persisted a reconciliation halt.
pub fn render_error(error: &BridgeError) -> String {
    format!(
        concat!(
            "{{",
            "\"schema\":{},",
            "\"status\":\"error\",",
            "\"code\":{},",
            "\"message\":{},",
            "\"requires_status_check\":true",
            "}}"
        ),
        quote(PAPER_RESPONSE_SCHEMA),
        quote(error_code(error)),
        quote(&error.to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_json_strings() {
        assert_eq!(quote("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"",);
    }

    #[test]
    fn preserves_large_integer_precision() {
        assert_eq!(
            integer(u128::MAX),
            "\"340282366920938463463374607431768211455\"",
        );
    }

    #[test]
    fn errors_require_status_check() {
        let error = BridgeError::Protocol("invalid request");

        let json = render_error(&error);

        assert!(json.contains("\"requires_status_check\":true"));
    }
}

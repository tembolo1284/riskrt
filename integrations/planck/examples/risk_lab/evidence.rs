//! Independent verification of actual Planck execution
//! evidence from two paper client sessions.

use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

use planck_wire::{CancelReason, Liquidity, OrderAccepted, VenueMessage};

use super::input::invalid;

use super::model::{CANCEL_LOTS, MAKER_LOTS, PRICE_TICKS, TAKER_LOTS, WIRE_ID};

pub const MAX_CLOCK_SKEW_NS: u64 = 5_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchedTrade {
    pub maker_order_id: u64,

    pub taker_order_id: u64,

    pub match_id: u64,

    pub quantity: u32,

    pub price_ticks: i32,

    pub timestamp_ns: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletedTrade {
    pub matched: MatchedTrade,

    pub canceled_lots: u32,

    pub canceled_at_ns: u64,
}

pub fn wall_clock_ns() -> io::Result<u64> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid("invalid local wall clock"))?;

    u64::try_from(duration.as_nanos()).map_err(|_| invalid("wall clock conversion overflow"))
}

/// Validate the raw timestamp before it enters
/// riskrt's accounting reconciliation.
///
/// Historical replay uses the originally recorded
/// clock mapping rather than the current wall clock.
pub fn validate_live_clock(message: VenueMessage, now_ns: u64) -> io::Result<()> {
    let timestamp = match message {
        VenueMessage::OrderAccepted(report) => report.timestamp,

        VenueMessage::Executed(report) => report.timestamp,

        VenueMessage::Canceled(report) => report.timestamp,

        _ => {
            return Err(invalid("unexpected or untimestamped venue report"));
        }
    };

    if timestamp == 0 || now_ns == 0 || timestamp.abs_diff(now_ns) > MAX_CLOCK_SKEW_NS {
        return Err(invalid("Planck timestamp outside permitted clock window"));
    }

    Ok(())
}

fn acceptance(message: VenueMessage) -> io::Result<OrderAccepted> {
    let VenueMessage::OrderAccepted(accepted) = message else {
        return Err(invalid("expected order acceptance"));
    };

    if accepted.client_order_id != WIRE_ID || accepted.order_id == 0 || accepted.timestamp == 0 {
        return Err(invalid("invalid accepted order identity"));
    }

    Ok(accepted)
}

pub fn verify_maker_working(reports: &[VenueMessage]) -> io::Result<u64> {
    let [accepted] = reports else {
        return Err(invalid("expected exactly one maker acceptance"));
    };

    Ok(acceptance(*accepted)?.order_id)
}

pub fn verify_match(maker: &[VenueMessage], taker: &[VenueMessage]) -> io::Result<MatchedTrade> {
    let [maker_accepted, VenueMessage::Executed(maker_fill)] = maker else {
        return Err(invalid("invalid maker execution history"));
    };

    let [taker_accepted, VenueMessage::Executed(taker_fill)] = taker else {
        return Err(invalid("invalid taker execution history"));
    };

    let maker_accepted = acceptance(*maker_accepted)?;

    let taker_accepted = acceptance(*taker_accepted)?;

    if maker_accepted.order_id == taker_accepted.order_id {
        return Err(invalid("maker and taker order identities overlap"));
    }

    if maker_fill.order_id != maker_accepted.order_id
        || taker_fill.order_id != taker_accepted.order_id
    {
        return Err(invalid("execution order identity mismatch"));
    }

    if maker_fill.match_id == 0 || maker_fill.match_id != taker_fill.match_id {
        return Err(invalid("match identifier mismatch"));
    }

    if maker_fill.liquidity != Liquidity::Maker || taker_fill.liquidity != Liquidity::Taker {
        return Err(invalid("unexpected liquidity classification"));
    }

    if maker_fill.price != PRICE_TICKS
        || taker_fill.price != PRICE_TICKS
        || maker_fill.qty != TAKER_LOTS
        || taker_fill.qty != TAKER_LOTS
        || maker_fill.leaves != CANCEL_LOTS
        || taker_fill.leaves != 0
    {
        return Err(invalid("unexpected matched economics"));
    }

    if maker_fill.timestamp == 0
        || maker_fill.timestamp != taker_fill.timestamp
        || maker_fill.timestamp < maker_accepted.timestamp
        || taker_fill.timestamp < taker_accepted.timestamp
    {
        return Err(invalid("inconsistent execution timestamps"));
    }

    Ok(MatchedTrade {
        maker_order_id: maker_accepted.order_id,

        taker_order_id: taker_accepted.order_id,

        match_id: maker_fill.match_id,

        quantity: maker_fill.qty,

        price_ticks: maker_fill.price,

        timestamp_ns: maker_fill.timestamp,
    })
}

pub fn verify_completed(
    maker: &[VenueMessage],
    taker: &[VenueMessage],
) -> io::Result<CompletedTrade> {
    let Some((last, prefix)) = maker.split_last() else {
        return Err(invalid("missing maker terminal history"));
    };

    let matched = verify_match(prefix, taker)?;

    let VenueMessage::Canceled(canceled) = *last else {
        return Err(invalid("expected maker cancellation report"));
    };

    if canceled.order_id != matched.maker_order_id
        || canceled.reason != CancelReason::UserRequested
        || canceled.qty != CANCEL_LOTS
        || canceled.timestamp < matched.timestamp_ns
    {
        return Err(invalid("unexpected maker cancellation evidence"));
    }

    if matched.quantity.checked_add(canceled.qty) != Some(MAKER_LOTS) {
        return Err(invalid("maker quantity conservation failed"));
    }

    Ok(CompletedTrade {
        matched,

        canceled_lots: canceled.qty,

        canceled_at_ns: canceled.timestamp,
    })
}

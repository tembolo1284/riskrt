#[path = "../examples/risk_lab/input.rs"]
mod input;

#[path = "../examples/risk_lab/model.rs"]
mod model;

#[path = "../examples/risk_lab/evidence.rs"]
mod evidence;

use std::path::Path;

use planck_wire::{CancelReason, Canceled, Executed, Liquidity, OrderAccepted, VenueMessage};

use riskrt_crypto::Asset;

use input::{LabInput, Mode};

use model::{
    CANCEL_LOTS, INITIAL_CASH, PRICE_TICKS, Role, TAKER_LOTS, WIRE_ID, genesis, report_clock,
};

use evidence::{
    MAX_CLOCK_SKEW_NS, validate_live_clock, verify_completed, verify_maker_working, verify_match,
    wall_clock_ns,
};

const NOW_NS: u64 = 1_700_000_000_000_000_000;

fn input_args(endpoint: &str) -> Vec<String> {
    ["execute", endpoint, "/tmp/run-contract/riskrt-state"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn reports() -> (Vec<VenueMessage>, Vec<VenueMessage>) {
    let maker = vec![
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: WIRE_ID,
            order_id: 11,
            timestamp: NOW_NS,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Maker,
            order_id: 11,
            match_id: 99,
            price: PRICE_TICKS,
            qty: TAKER_LOTS,
            leaves: CANCEL_LOTS,
            timestamp: NOW_NS + 1_000,
        }),
        VenueMessage::Canceled(Canceled {
            order_id: 11,
            qty: CANCEL_LOTS,
            timestamp: NOW_NS + 2_000,
            reason: CancelReason::UserRequested,
        }),
    ];

    let taker = vec![
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: WIRE_ID,
            order_id: 12,
            timestamp: NOW_NS + 1_000,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Taker,
            order_id: 12,
            match_id: 99,
            price: PRICE_TICKS,
            qty: TAKER_LOTS,
            leaves: 0,
            timestamp: NOW_NS + 1_000,
        }),
    ];

    (maker, taker)
}

#[test]
fn accepts_explicit_loopback_lab() {
    let input = LabInput::parse(input_args("127.0.0.1:1234"), "111\n222\n").unwrap();

    assert_eq!(input.mode, Mode::Execute);

    assert_eq!(input.endpoint.port(), 1234);

    assert_eq!(input.tokens, [111, 222]);

    assert_eq!(
        input.state_dir,
        Path::new("/tmp/run-contract/riskrt-state",),
    );
}

#[test]
fn rejects_non_loopback_venue() {
    assert!(LabInput::parse(input_args("192.0.2.1:1234"), "111\n222\n",).is_err());
}

#[test]
fn rejects_duplicate_login_tokens() {
    assert!(LabInput::parse(input_args("127.0.0.1:1234"), "111\n111\n",).is_err());
}

#[test]
fn rejects_missing_synthetic_token() {
    assert!(LabInput::parse(input_args("127.0.0.1:1234"), "111\n",).is_err());
}

#[test]
fn real_engine_clock_converts_nanoseconds() {
    let clock = report_clock();

    assert_eq!(clock.unix_seconds(NOW_NS).unwrap(), 1_700_000_000,);

    assert_eq!(
        clock.unix_seconds(NOW_NS + 1_999_999_999,).unwrap(),
        1_700_000_001,
    );
}

#[test]
fn live_timestamp_rejects_wrong_clock_domain() {
    let message = VenueMessage::OrderAccepted(OrderAccepted {
        client_order_id: WIRE_ID,
        order_id: 11,

        // Incorrectly expressed in milliseconds.
        timestamp: NOW_NS / 1_000_000,
    });

    assert!(validate_live_clock(message, NOW_NS,).is_err());
}

#[test]
fn live_timestamp_enforces_clock_window() {
    let accepted = VenueMessage::OrderAccepted(OrderAccepted {
        client_order_id: WIRE_ID,
        order_id: 11,
        timestamp: NOW_NS,
    });

    assert!(validate_live_clock(accepted, NOW_NS + MAX_CLOCK_SKEW_NS,).is_ok());

    assert!(validate_live_clock(accepted, NOW_NS + MAX_CLOCK_SKEW_NS + 1,).is_err());
}

#[test]
fn local_wall_clock_is_nonzero() {
    assert!(wall_clock_ns().unwrap() > 0);
}

#[test]
fn independent_portfolios_have_expected_inventory() {
    let root = Path::new("/tmp/run-contract/riskrt-state");

    let maker_scope = Role::Maker.scope(root).unwrap();

    let taker_scope = Role::Taker.scope(root).unwrap();

    assert_ne!(maker_scope, taker_scope);

    let maker = genesis(&maker_scope, Role::Maker).unwrap();

    let taker = genesis(&taker_scope, Role::Taker).unwrap();

    assert_eq!(maker.ledger.balances[&Asset::Btc], 0,);

    assert_eq!(taker.ledger.balances[&Asset::Btc], u128::from(TAKER_LOTS),);

    assert_eq!(maker.ledger.cash_usd_atoms, INITIAL_CASH,);

    assert_eq!(taker.ledger.cash_usd_atoms, INITIAL_CASH,);
}

#[test]
fn complete_trade_evidence_agrees() {
    let (maker, taker) = reports();

    assert_eq!(verify_maker_working(&maker[..1]).unwrap(), 11,);

    let matched = verify_match(&maker[..2], &taker).unwrap();

    assert_eq!(matched.match_id, 99);

    let complete = verify_completed(&maker, &taker).unwrap();

    assert_eq!(complete.canceled_lots, CANCEL_LOTS,);
}

#[test]
fn rejects_different_match_identifiers() {
    let (maker, mut taker) = reports();

    if let VenueMessage::Executed(fill) = &mut taker[1] {
        fill.match_id += 1;
    }

    assert!(verify_completed(&maker, &taker,).is_err());
}

#[test]
fn rejects_different_execution_prices() {
    let (maker, mut taker) = reports();

    if let VenueMessage::Executed(fill) = &mut taker[1] {
        fill.price += 1;
    }

    assert!(verify_completed(&maker, &taker,).is_err());
}

#[test]
fn rejects_missing_residual_cancellation() {
    let (mut maker, taker) = reports();

    maker.pop();

    assert!(verify_completed(&maker, &taker,).is_err());
}

#[test]
fn rejects_incorrect_canceled_quantity() {
    let (mut maker, taker) = reports();

    if let VenueMessage::Canceled(canceled) = &mut maker[2] {
        canceled.qty -= 1;
    }

    assert!(verify_completed(&maker, &taker,).is_err());
}

#[test]
fn rejects_inconsistent_execution_timestamps() {
    let (maker, mut taker) = reports();

    if let VenueMessage::Executed(fill) = &mut taker[1] {
        fill.timestamp += 1;
    }

    assert!(verify_completed(&maker, &taker,).is_err());
}

//! Controlled loopback Planck protocol peer.
//!
//! This is a deterministic test peer, not a matching
//! engine and not an exchange simulator.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use planck_wire::{
    CancelOrder, CancelReason, Canceled, Executed, Liquidity, LoginAccepted, LoginRequest, Message,
    NewOrder, OrderAccepted, Side, TimeInForce,
};

use riskrt_planck::gate::unix_millis;

use crate::tcp_fixture::{FILL_LOTS, LOTS, OPEN_LOTS, PRICE_TICKS, VENUE, VENUE_ORDER_ID, WIRE_ID};

pub const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    NoOrder,

    IncompleteReplay,

    PartialAndCancel,

    DisconnectAfterOrder,

    PartialAndDisconnect,
}

pub fn spawn(scenario: Scenario) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();

    let address = listener.local_addr().unwrap();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();

        stream.set_read_timeout(Some(TIMEOUT)).unwrap();

        stream.set_write_timeout(Some(TIMEOUT)).unwrap();

        run(&mut stream, scenario);
    });

    (address, handle)
}

// After an uncertain send, even an explicit identity refusal is not a
// terminal execution receipt. No additional bytes may follow this login.
pub fn refuse_login(reason: planck_wire::LoginRejectReason) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut bytes = [0; LoginRequest::SIZE];
        stream.read_exact(&mut bytes).unwrap();
        let login = LoginRequest::decode(&bytes).unwrap();
        assert_eq!(login.known, VENUE);
        assert_eq!(login.epoch, 100);
        assert_eq!(login.next_report, 1);
        stream
            .write_all(&planck_wire::LoginRejected { reason }.to_bytes())
            .unwrap();
        expect_eof(&mut stream);
    });
    (address, handle)
}

fn run(stream: &mut TcpStream, scenario: Scenario) {
    let mut login_bytes = [0_u8; <LoginRequest as Message>::SIZE];

    stream.read_exact(&mut login_bytes).unwrap();

    let login = LoginRequest::decode(&login_bytes).unwrap();

    assert_eq!(login.protocol_version, planck_wire::PROTOCOL_VERSION);
    assert_eq!(login.known, VENUE);
    assert_eq!(login.epoch, 100);
    assert_eq!(login.next_report, 1);

    let live_from = if scenario == Scenario::IncompleteReplay {
        2
    } else {
        1
    };

    let accepted = LoginAccepted {
        session_id: 7,

        idle_timeout_ms: 3_000,

        epoch: 100,

        next_report: 1,

        live_from,

        last_client_order_id: 0,
        venue: VENUE,
    };

    stream.write_all(&accepted.to_bytes()).unwrap();

    if matches!(scenario, Scenario::NoOrder | Scenario::IncompleteReplay) {
        expect_eof(stream);

        return;
    }

    let mut order_bytes = [0_u8; <NewOrder as Message>::SIZE];

    stream.read_exact(&mut order_bytes).unwrap();

    let order = NewOrder::decode(&order_bytes).unwrap();

    assert_eq!(order.client_order_id, WIRE_ID);
    assert_eq!(order.symbol_id, 3);
    assert_eq!(order.side, Side::Buy);
    assert_eq!(order.price, PRICE_TICKS);
    assert_eq!(order.qty, LOTS);
    assert_eq!(order.tif, TimeInForce::Day);

    if scenario == Scenario::DisconnectAfterOrder {
        // The complete order reached the peer, but
        // the client will not receive an acceptance.
        return;
    }

    let accepted = OrderAccepted {
        client_order_id: WIRE_ID,

        order_id: VENUE_ORDER_ID,

        timestamp: unix_millis().unwrap(),
    };

    stream.write_all(&accepted.to_bytes()).unwrap();

    let fill = Executed {
        liquidity: Liquidity::Maker,

        order_id: VENUE_ORDER_ID,

        match_id: 99,

        price: PRICE_TICKS,

        qty: FILL_LOTS,

        leaves: OPEN_LOTS,

        timestamp: unix_millis().unwrap(),
    };

    stream.write_all(&fill.to_bytes()).unwrap();

    if scenario == Scenario::PartialAndDisconnect {
        return;
    }

    let mut cancel_bytes = [0_u8; <CancelOrder as Message>::SIZE];

    stream.read_exact(&mut cancel_bytes).unwrap();

    let cancel = CancelOrder::decode(&cancel_bytes).unwrap();

    assert_eq!(cancel.order_id, VENUE_ORDER_ID);

    let canceled = Canceled {
        order_id: VENUE_ORDER_ID,

        qty: OPEN_LOTS,

        timestamp: unix_millis().unwrap(),

        reason: CancelReason::UserRequested,
    };

    stream.write_all(&canceled.to_bytes()).unwrap();

    expect_eof(stream);
}

fn expect_eof(stream: &mut TcpStream) {
    let mut byte = [0_u8; 1];

    assert_eq!(
        stream.read(&mut byte).unwrap(),
        0,
        "unexpected additional transmission",
    );
}

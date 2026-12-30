#![cfg(unix)]
#[path = "../../../crates/riskrt-crypto/tests/support/checkpoints.rs"]
mod common;
#[path = "claims/fixture.rs"]
mod fixture;
#[path = "../../../crates/riskrt-crypto/tests/support/packages.rs"]
mod seed;
#[path = "claims/venue.rs"]
mod venue;
use fixture::Lab;
use pauli_planck::{
    ClientIds, OrderRegistry, PaperClaims, PaperPlan, ReportCheckpoint, ReportJournal,
};
use planck_wire::{Executed, Liquidity, VenueMessage};
use riskrt_crypto::{
    USD_ATOMS_PER_DOLLAR as USD,
    collateral::durable::packages::{
        Approval, Config, Request,
        Role::{self, Linear, Spot},
    },
};
use riskrt_planck::package::{Book, Channel, Desk, Error, Route, client_id};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn ready<'a>(l: &Lab, d: &'a Desk, both: bool) -> (Book<'a>, Approval) {
    let mut b = d.create(l.primary()).unwrap();
    let a = b.issue().unwrap().approval;
    for (role, id) in [(Spot, 7), (Linear, 8)] {
        l.send(role, b.consume(&a, role, 5000).unwrap(), Some(id));
        b.record(role).unwrap();
        if !both {
            break;
        }
    }
    (b, a)
}
fn first() -> Executed {
    Executed {
        liquidity: Liquidity::Maker,
        order_id: 7,
        match_id: 9,
        price: 9_000_000,
        qty: 400_000,
        leaves: 600_000,
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            .try_into()
            .unwrap(),
    }
}
fn hedge(f: Executed) -> Executed {
    Executed {
        order_id: 8,
        price: 9_100_000,
        qty: 1,
        leaves: 0,
        liquidity: Liquidity::Taker,
        ..f
    }
}
fn append(l: &Lab, role: Role, f: Executed) {
    push_report(l, role, VenueMessage::Executed(f))
}
fn push_report(l: &Lab, role: Role, message: VenueMessage) {
    let ids = l.ids(role);
    let mut r = ReportJournal::recover(&l.dir(role).join("reports.journal"), &ids).unwrap();
    let p = r.checkpoint().clone();
    let next = ReportCheckpoint::new(
        p.scope().clone(),
        p.client_id(),
        p.epoch(),
        p.next_report().checked_add(1).unwrap(),
    )
    .unwrap();
    r.append(&p, &message, &next).unwrap()
}

#[test]
fn partial_crossing_and_completion_never_reduce_the_hold() {
    let l = Lab::new();
    let d = l.desk();
    let p = l.primary();
    let (mut b, a) = ready(&l, &d, true);
    let f = first();
    let unit = 1_000_000_000_000_000_i128;
    let before = b.sync_fills(&a).unwrap();
    assert_eq!(
        (
            before.sequence,
            before.spot.remaining,
            before.linear.remaining
        ),
        (5, 1_000_000, 1)
    );
    append(&l, Spot, f);
    let x = b.sync_fills(&a).unwrap();
    assert_eq!(
        (x.sequence, x.spot.filled, x.spot.remaining),
        (6, 400_000, 600_000)
    );
    assert_eq!(
        (x.spot.quote_atoms, x.unmatched_base_atoms),
        (360 * USD, 4 * unit)
    );
    assert_eq!(b.snapshot().unwrap().balances, a.reservation().after);
    drop(b);
    assert_eq!(d.inspect_exposure(p, 6, &a).unwrap(), x);
    assert!(d.recover(p, 7).is_err());
    let mut b = d.recover(p, 6).unwrap();
    let saved = l.risk.bytes();
    append(&l, Spot, f);
    assert_eq!(b.sync_fills(&a).unwrap(), x);
    assert_eq!(l.risk.bytes(), saved);
    append(&l, Linear, hedge(f));
    let y = b.sync_fills(&a).unwrap();
    assert_eq!((y.sequence, y.linear.filled, y.linear.remaining), (7, 1, 0));
    assert_eq!(
        (y.linear.quote_atoms, y.linear.signed_base_atoms),
        (910 * USD, -10 * unit)
    );
    assert_eq!(y.unmatched_base_atoms, -6 * unit);
    assert_eq!(b.snapshot().unwrap().balances, a.reservation().after);
    append(
        &l,
        Spot,
        Executed {
            match_id: 2,
            price: 8_999_999,
            qty: 600_000,
            leaves: 0,
            ..f
        },
    );
    append(&l, Spot, f);
    let z = b.sync_fills(&a).unwrap();
    assert_eq!(
        (z.sequence, z.spot.remaining, z.unmatched_base_atoms),
        (8, 0, 0)
    );
    assert_eq!(z.spot.quote_atoms, 900 * USD - 60_000_000_000_000);
    assert!(b.release_unsent(&a, "flat").is_err());
    drop(b);
    let saved = l.risk.bytes();
    assert_eq!(d.retained_sequence().unwrap(), 8);
    let mut b = d.recover(p, 8).unwrap();
    assert_eq!(b.sync_fills(&a).unwrap(), z);
    assert_eq!(b.snapshot().unwrap().balances, a.reservation().after);
    assert_eq!(l.risk.bytes(), saved);
}

#[test]
fn pending_acceptance_and_fill_are_recovered_without_a_second_plan() {
    let l = Lab::new();
    let d = l.desk();
    let p = l.primary();
    let mut b = d.create(p).unwrap();
    let a = b.issue().unwrap().approval;
    l.send(Spot, b.consume(&a, Spot, 5000).unwrap(), Some(7));
    append(&l, Spot, first());
    drop(b);
    let mut b = d.recover(p, 2).unwrap();
    assert!(b.sync_fills(&a).is_err());
    let ack = b.record(Spot).unwrap();
    assert!(matches!(b.consume(&a, Linear, 5000), Err(Error::Evidence)));
    assert_eq!(b.sync_fills(&a).unwrap().sequence, 4);
    assert_eq!(b.record(Spot).unwrap(), ack);
    assert!(b.consume(&a, Linear, 5000).is_err());
    assert_eq!(b.progress().unwrap().sequence, 4);
}

#[test]
fn a_truncated_or_substituted_valid_source_cannot_replace_recorded_fills() {
    let l = Lab::new();
    let d = l.desk();
    let p = l.primary();
    let (mut b, a) = ready(&l, &d, false);
    let file = l.dir(Spot).join("reports.journal");
    let ack = fs::read(&file).unwrap();
    let f = first();
    append(&l, Spot, f);
    let x = b.sync_fills(&a).unwrap();
    let saved = l.risk.bytes();
    fs::write(&file, &ack).unwrap();
    assert!(matches!(b.sync_fills(&a), Err(Error::Evidence)));
    drop(b);
    assert!(matches!(d.recover(p, 4), Err(Error::Evidence)));
    for changed in [
        Executed { match_id: 3, ..f },
        Executed {
            price: f.price - 1,
            ..f
        },
        Executed {
            liquidity: Liquidity::Taker,
            ..f
        },
    ] {
        fs::write(&file, &ack).unwrap();
        append(&l, Spot, changed);
        assert!(matches!(d.recover(p, 4), Err(Error::Evidence)));
    }
    assert_eq!(d.inspect_exposure(p, 4, &a).unwrap(), x);
    assert_eq!(l.risk.bytes(), saved);
}

#[test]
fn invalid_second_source_blocks_both_suffixes() {
    let l = Lab::new();
    let d = l.desk();
    let (mut b, a) = ready(&l, &d, true);
    let f = first();
    let h = hedge(f);
    let file = l.dir(Linear).join("reports.journal");
    let ack = fs::read(&file).unwrap();
    let saved = l.risk.bytes();
    append(&l, Spot, f);
    for bad in [
        Executed {
            price: h.price - 1,
            ..h
        },
        Executed { qty: 2, ..h },
        Executed { leaves: 1, ..h },
        Executed { timestamp: 1, ..h },
        Executed {
            timestamp: u64::MAX,
            ..h
        },
        Executed { order_id: 7, ..h },
    ] {
        fs::write(&file, &ack).unwrap();
        append(&l, Linear, bad);
        assert!(b.sync_fills(&a).is_err());
        assert_eq!(l.risk.bytes(), saved);
    }
    fs::write(&file, ack).unwrap();
    append(&l, Linear, h);
    assert_eq!(b.sync_fills(&a).unwrap().sequence, 7);
}

#[test]
fn conflicting_duplicate_and_backdated_fill_are_refused() {
    let l = Lab::new();
    let d = l.desk();
    let (mut b, a) = ready(&l, &d, false);
    let f = first();
    append(&l, Spot, f);
    b.sync_fills(&a).unwrap();
    let file = l.dir(Spot).join("reports.journal");
    let good = fs::read(&file).unwrap();
    let saved = l.risk.bytes();
    for bad in [
        Executed {
            price: f.price - 1,
            ..f
        },
        Executed {
            timestamp: f.timestamp - 1,
            ..f
        },
        Executed {
            match_id: 3,
            qty: 1,
            leaves: 599_999,
            timestamp: f.timestamp - 1,
            ..f
        },
    ] {
        fs::write(&file, &good).unwrap();
        append(&l, Spot, bad);
        assert!(b.sync_fills(&a).is_err());
        assert_eq!(l.risk.bytes(), saved);
    }
}

#[test]
fn locked_pair_monitor_keeps_holds_and_checks_report_prefix() {
    use riskrt_crypto::{
        Asset::Btc,
        collateral::durable::packages::{ExposureLimits, SpotMark},
    };
    let mut l = Lab::new();
    l.cfg = l
        .cfg
        .clone()
        .with_exposure_limits(ExposureLimits {
            asset: Btc,
            max_base_atoms: 0,
            max_usd_cents: 36_000,
            max_duration_ns: 30_000_000_000,
            max_mark_age_ns: 30_000_000_000,
        })
        .unwrap();
    let d = l.desk();
    let (mut b, a) = ready(&l, &d, true);
    let f = first();
    append(&l, Spot, f);
    let mark = Some(SpotMark {
        asset: Btc,
        ticks: 9_000_000,
        at_ns: f.timestamp,
    });
    assert!(b.sync_fills(&a).is_err());
    let x = b.monitor(&a, mark).unwrap();
    assert!(x.alerts.size && !x.alerts.usd);
    assert_eq!((x.sequence, x.current_cents), (7, Some(36_000)));
    drop(b);
    let mut b = d.recover(l.primary(), 7).unwrap();
    assert_eq!(b.last_review().unwrap(), Some(x));
    append(&l, Spot, f);
    let y = b.monitor(&a, None).unwrap();
    assert_eq!((y.sequence, y.net_base_atoms), (8, x.net_base_atoms));
    assert!(y.alerts.market && y.alerts.size);
    assert_eq!(b.snapshot().unwrap().balances, a.reservation().after);
    let saved = l.risk.bytes();
    append(
        &l,
        Spot,
        Executed {
            price: f.price - 1,
            ..f
        },
    );
    assert!(b.monitor(&a, mark).is_err());
    assert_eq!(l.risk.bytes(), saved);
}

#[test]
fn hedge_requires_unused_target_and_complete_locked_reports() {
    use riskrt_crypto::{
        Asset::Btc,
        collateral::durable::packages::{ExposureLimits, HedgeRequest, SpotMark},
    };
    for both in [false, true] {
        let mut l = Lab::new();
        l.cfg = l
            .cfg
            .clone()
            .with_exposure_limits(ExposureLimits {
                asset: Btc,
                max_base_atoms: 10_000_000_000_000_000,
                max_usd_cents: 90_000,
                max_mark_age_ns: 30_000_000_000,
                max_duration_ns: 30_000_000_000,
            })
            .unwrap()
            .with_hedge_slippage(10)
            .unwrap();
        let d = l.desk();
        let (mut b, a) = ready(&l, &d, both);
        let f = first();
        append(&l, Spot, f);
        let mark = SpotMark {
            asset: Btc,
            ticks: 9_000_000,
            at_ns: f.timestamp,
        };
        let x = b.monitor(&a, Some(mark)).unwrap();
        let mut q = HedgeRequest {
            role: Linear,
            signed_quantity: -1,
            limit_ticks: 9_100_000,
            linear_ticks: 9_100_000,
            linear_id: l.r.package.change.instrument_id.clone(),
            linear_at_ns: f.timestamp,
            spot: mark,
            review_sequence: x.sequence,
            expires_ns: f.timestamp + 5_000_000_000,
        };
        assert!(b.approve_hedge(&a, &q).is_err());
        let next = Executed {
            match_id: 99,
            qty: 600_000,
            leaves: 0,
            ..first()
        };
        append(&l, Spot, next);
        let saved = l.risk.bytes();
        assert!(b.approve_hedge(&a, &q).is_err());
        assert_eq!(l.risk.bytes(), saved);
        q.spot.at_ns = next.timestamp;
        q.linear_at_ns = next.timestamp;
        q.review_sequence = b.monitor(&a, Some(q.spot)).unwrap().sequence;
        if both {
            assert!(b.approve_hedge(&a, &q).is_err());
            continue;
        }
        let h = b.approve_hedge(&a, &q).unwrap();
        drop(b);
        let mut b = d.recover(l.primary(), h.sequence).unwrap();
        let used = b.consume_hedge(&h, &q, "risk-only").unwrap();
        drop(b);
        let mut b = d.recover(l.primary(), used.sequence).unwrap();
        assert_eq!(b.hedge_record().unwrap().unwrap().used, Some(used));
        assert!(b.consume_hedge(&h, &q, "again").is_err());
        assert!(b.consume(&a, Linear, 1000).is_err());
        assert!(b.progress().unwrap().linear.is_none());
        assert_eq!(b.snapshot().unwrap().balances, a.reservation().after);
    }
}

use planck_wire::{CancelReason, CancelRejected, Canceled, OrderRejected, RejectCode};
use riskrt_crypto::collateral::durable::packages::{EndKind, Status};

fn cancel(l: &Lab, role: Role, id: u64, qty: u32, reason: CancelReason) {
    push_report(
        l,
        role,
        VenueMessage::Canceled(Canceled {
            order_id: id,
            qty,
            reason,
            timestamp: first().timestamp,
        }),
    )
}

// Use Pauli's native cancellation writer against a dedicated loopback peer.
fn request_cancel(l: &Lab) {
    use pauli_planck::{CancelClaims, CancelPlan, PaperWriteOutcome, TcpSession};
    use planck_wire::{CancelOrder, LoginAccepted, LoginRequest, Message};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };
    let d = l.dir(Spot);
    let ids = l.ids(Spot);
    let r = ReportJournal::recover(&d.join("reports.journal"), &ids).unwrap();
    let orders = OrderRegistry::recover(&d.join("orders.journal"), &ids, &r).unwrap();
    let claims = PaperClaims::recover(&d.join("claims.journal"), &orders, &r).unwrap();
    let mut cancels =
        CancelClaims::recover(&d.join("cancels.journal"), &claims, &orders, &r).unwrap();
    let plan = CancelPlan::prepare(&claims, &orders, &r, 1, 5000).unwrap();
    let token = plan.confirmation();
    let approved = plan.approve(&token).unwrap();
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = peer.local_addr().unwrap();
    let timeout = Duration::from_secs(5);
    let server = thread::spawn(move || {
        let (mut s, _) = peer.accept().unwrap();
        s.set_read_timeout(Some(timeout)).unwrap();
        let mut req = [0; LoginRequest::SIZE];
        s.read_exact(&mut req).unwrap();
        let q = LoginRequest::decode(&req).unwrap();
        assert_eq!(q.known, fixture::VENUE);
        assert_eq!(q.epoch, 100);
        let response = LoginAccepted {
            session_id: q.client_id as u16,
            epoch: 100,
            next_report: q.next_report,
            live_from: q.next_report,
            last_client_order_id: 1,
            idle_timeout_ms: 0,
            venue: fixture::VENUE,
        };
        s.write_all(&response.to_bytes()).unwrap();
        let mut buf = [0; CancelOrder::SIZE];
        s.read_exact(&mut buf).unwrap();
        assert_eq!(CancelOrder::decode(&buf).unwrap().order_id, 7);
        assert_eq!(s.read(&mut [0]).unwrap(), 0);
    });
    let mut tcp = TcpSession::connect(address, &ids, Some(r.checkpoint()), 99, timeout).unwrap();
    let result = tcp
        .cancel_paper(&orders, &r, &claims, &mut cancels, approved)
        .unwrap();
    result.persistence.unwrap();
    assert_eq!(result.outcome, PaperWriteOutcome::WriteCompleted);
    tcp.close();
    server.join().unwrap();
}

#[test]
fn terminal_cancel_race_and_replay_under_both_locks() {
    let l = Lab::new();
    let d = l.desk();
    let (mut b, a) = ready(&l, &d, true);
    append(&l, Spot, first());
    b.sync_fills(&a).unwrap();
    request_cancel(&l);
    assert!(matches!(b.reconcile_terminal(&a), Err(Error::Unresolved)));
    cancel(&l, Linear, 8, 1, CancelReason::Disconnected);
    let file = l.dir(Spot).join("reports.journal");
    let prefix = fs::read(&file).unwrap();
    let late = Executed {
        match_id: 17,
        qty: 200_000,
        leaves: 400_000,
        ..first()
    };
    append(&l, Spot, late);
    let response = VenueMessage::Canceled(Canceled {
        order_id: 7,
        qty: 400_000,
        reason: CancelReason::UserRequested,
        timestamp: first().timestamp,
    });
    push_report(&l, Spot, response);
    let saved = l.risk.bytes();
    assert!(matches!(b.reconcile_terminal(&a), Err(Error::Evidence)));
    assert_eq!(saved, l.risk.bytes());
    b.sync_fills(&a).unwrap();
    let x = b.reconcile_terminal(&a).unwrap();
    assert_eq!(
        (x.ends[0].kind, x.ends[1].kind),
        (EndKind::Cancelled, EndKind::Disconnected)
    );
    assert_eq!(
        (x.exposure.spot.filled, x.ends[0].cancelled),
        (600_000, 400_000)
    );
    assert_eq!(x.gross_usd_atoms, 660 * USD);
    assert_eq!(
        x.balances.after.cash_free_atoms,
        a.reservation().after.cash_free_atoms
    );
    let saved = l.risk.bytes();
    push_report(&l, Spot, response);
    append(&l, Spot, late);
    assert_eq!(b.reconcile_terminal(&a).unwrap(), x);
    let floor = x.exposure.sequence;
    drop(b);
    let b = d.recover(l.primary(), floor).unwrap();
    assert_eq!(b.terminal_receipt().unwrap(), Some(x));
    fs::write(&file, &prefix).unwrap();
    assert!(b.snapshot().is_err());
    drop(b);
    assert!(d.recover(l.primary(), floor).is_err());
    append(&l, Spot, late);
    cancel(&l, Spot, 7, 400_000, CancelReason::Disconnected);
    assert!(d.recover(l.primary(), floor).is_err());
    assert_eq!(saved, l.risk.bytes());
}

#[test]
fn terminal_cancel_refusal_never_releases_working_order() {
    let l = Lab::new();
    let d = l.desk();
    let (mut b, a) = ready(&l, &d, false);
    request_cancel(&l);
    assert!(b.consume(&a, Linear, 1000).is_err());
    let reply = VenueMessage::CancelRejected(CancelRejected {
        reason: RejectCode::UnknownOrder,
        order_id: 7,
    });
    push_report(&l, Spot, reply);
    let saved = l.risk.bytes();
    assert!(matches!(b.reconcile_terminal(&a), Err(Error::Unresolved)));
    assert_eq!(saved, l.risk.bytes());
    let f = Executed {
        qty: 1_000_000,
        leaves: 0,
        ..first()
    };
    append(&l, Spot, f);
    b.sync_fills(&a).unwrap();
    let x = b.reconcile_terminal(&a).unwrap();
    assert_eq!(x.ends[0].kind, EndKind::Filled);
    assert_eq!(x.gross_usd_atoms, 300 * USD);
    assert!(x.balances.after.active.unwrap().frozen);
}

#[test]
fn terminal_rejected_order_is_distinct_from_missing_outcome() {
    let l = Lab::new();
    let d = l.desk();
    let mut b = d.create(l.primary()).unwrap();
    let initial = b.snapshot().unwrap().balances;
    let a = b.issue().unwrap().approval;
    let plan = b.consume(&a, Spot, 5000).unwrap();
    assert!(b.reconcile_terminal(&a).is_err());
    l.send(Spot, plan, None);
    assert!(b.reconcile_terminal(&a).is_err());
    let report = VenueMessage::OrderRejected(OrderRejected {
        client_order_id: 1,
        reason: RejectCode::PriceOutOfBand,
    });
    push_report(&l, Spot, report);
    let x = b.reconcile_terminal(&a).unwrap();
    assert_eq!(x.ends[0].kind, EndKind::Rejected);
    assert_eq!(x.ends[1].kind, EndKind::Unused);
    assert_eq!(x.balances.after.cash_free_atoms, initial.cash_free_atoms);
    assert_eq!(
        x.balances.after.collateral_free_atoms,
        initial.collateral_free_atoms
    );
    assert!(x.balances.after.active.is_none());
    assert_eq!(b.issue().unwrap().status, Status::Released);
    push_report(&l, Spot, report);
    drop(b);
    let mut b = d.recover(l.primary(), x.exposure.sequence).unwrap();
    assert_eq!(b.reconcile_terminal(&a).unwrap(), x);
    assert!(b.consume(&a, Linear, 1000).is_err());
}

#[test]
fn terminal_requires_claim_and_exact_remainder() {
    let l = Lab::new();
    let d = l.desk();
    let (mut b, a) = ready(&l, &d, false);
    let file = l.dir(Spot).join("reports.journal");
    let ack = fs::read(&file).unwrap();
    let saved = l.risk.bytes();
    for (qty, reason) in [
        (1_000_000, CancelReason::UserRequested),
        (999_999, CancelReason::Disconnected),
        (1_000_000, CancelReason::Unfilled),
    ] {
        fs::write(&file, &ack).unwrap();
        cancel(&l, Spot, 7, qty, reason);
        assert!(b.reconcile_terminal(&a).is_err());
        assert_eq!(saved, l.risk.bytes());
    }
    fs::write(&file, &ack).unwrap();
    let before = first().timestamp;
    std::thread::sleep(std::time::Duration::from_millis(3));
    request_cancel(&l);
    assert!(b.reconcile_terminal(&a).is_err());
    for timestamp in [before, u64::MAX] {
        push_report(
            &l,
            Spot,
            VenueMessage::Canceled(Canceled {
                order_id: 7,
                qty: 1_000_000,
                reason: CancelReason::UserRequested,
                timestamp,
            }),
        );
        assert!(matches!(b.reconcile_terminal(&a), Err(Error::Evidence)));
        assert_eq!(saved, l.risk.bytes());
        fs::write(&file, &ack).unwrap();
    }
    cancel(&l, Spot, 7, 1_000_000, CancelReason::UserRequested);
    let ids = l.ids(Linear);
    assert!(b.reconcile_terminal(&a).is_err());
    drop(ids);
    assert_eq!(saved, l.risk.bytes());
    let x = b.reconcile_terminal(&a).unwrap();
    assert!(x.balances.after.active.is_none());
    let path = l.dir(Spot).join("cancels.journal");
    let bytes = fs::read(&path).unwrap();
    let end = bytes[..bytes.len() - 1]
        .iter()
        .rposition(|&v| v == b'\n')
        .unwrap();
    fs::write(&path, &bytes[..=end]).unwrap();
    assert!(b.snapshot().is_err());
    drop(b);
    assert!(d.recover(l.primary(), x.exposure.sequence).is_err());
}

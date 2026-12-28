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
use riskrt_planck::package::{Book, Channel, Desk, Route, client_id, hedge_client_id};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use planck_wire::{CancelReason, Canceled, OrderRejected, RejectCode};
use riskrt_crypto::{
    Asset,
    collateral::durable::packages::{
        EndKind, ExposureLimits, HedgeApproval, HedgeRequest, SpotMark,
    },
};
use std::num::NonZeroU16;

// Avoid inheriting another test's journal locks across process creation.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        .try_into()
        .unwrap()
}
fn quote() -> SpotMark {
    SpotMark {
        asset: Asset::Btc,
        ticks: 9_000_000,
        at_ns: time(),
    }
}
fn fill(id: u64, n: u32, leaves: u32, mid: u64) -> Executed {
    Executed {
        liquidity: Liquidity::Maker,
        order_id: id,
        match_id: mid,
        price: if n == 1 { 9_100_000 } else { 9_000_000 },
        qty: n,
        leaves,
        timestamp: time(),
    }
}
fn push(l: &Lab, role: Role, message: VenueMessage) {
    let ids = l.ids(role);
    let mut journal = ReportJournal::recover(&l.dir(role).join("reports.journal"), &ids).unwrap();
    let p = journal.checkpoint().clone();
    let n = ReportCheckpoint::new(
        p.scope().clone(),
        p.client_id(),
        p.epoch(),
        p.next_report().checked_add(1).unwrap(),
    )
    .unwrap();
    journal.append(&p, &message, &n).unwrap()
}
fn limits(c: Config) -> Config {
    c.with_exposure_limits(ExposureLimits {
        asset: Asset::Btc,
        max_base_atoms: 10_000_000_000_000_000,
        max_usd_cents: 90_000,
        max_duration_ns: 30_000_000_000,
        max_mark_age_ns: 30_000_000_000,
    })
    .unwrap()
    .with_hedge_slippage(10)
    .unwrap()
}
fn setup() -> (Lab, Desk) {
    let mut l = Lab::new();
    l.cfg = limits(l.cfg.clone());
    let route = |c| {
        Desk::new_with_hedge(
            l.cfg.clone(),
            l.route.clone(),
            l.r.clone(),
            &l.source.0,
            NonZeroU16::new(c).unwrap(),
        )
    };
    assert!(route(7).is_err() && route(8).is_err());
    let d = route(9).unwrap();
    (l, d)
}
fn begin<'a>(l: &mut Lab, d: &'a Desk, target: Role) -> (Book<'a>, Approval, HedgeApproval) {
    let mut b = d.create(l.primary()).unwrap();
    let a = b.issue().unwrap().approval;
    let (source, n, delta, limit) = if target == Linear {
        (Spot, 1_000_000, -1, 9_100_000)
    } else {
        (Linear, 1, 1_000_000, 9_000_000)
    };
    l.send(source, b.consume(&a, source, 5000).unwrap(), Some(22));
    b.record(source).unwrap();
    push(l, source, VenueMessage::Executed(fill(22, n, 0, 11)));
    let spot = quote();
    let rev = b.monitor(&a, Some(spot)).unwrap();
    let q = HedgeRequest {
        role: target,
        signed_quantity: delta,
        limit_ticks: limit,
        review_sequence: rev.sequence,
        spot,
        expires_ns: spot.at_ns + 10_000_000_000,
        linear_ticks: 9_100_000,
        linear_at_ns: spot.at_ns,
        linear_id: l.r.package.change.instrument_id.clone(),
    };
    let h = b.approve_hedge(&a, &q).unwrap();
    assert!(b.consume_hedge(&h, &q, "bypass").is_err());
    assert!(b.prepare_hedge(&h, &q, 3000).is_err());
    l.hedge = Some(target);
    let (ch, leg) = if target == Linear {
        (&mut l.route.linear, &mut l.r.linear)
    } else {
        (&mut l.route.spot, &mut l.r.spot)
    };
    ch.client = NonZeroU16::new(9).unwrap();
    leg.client_order_id = hedge_client_id(&h);
    l.register(target);
    (b, a, h)
}

#[test]
fn hedge_third_client_replay_both_directions_and_torn_writes() {
    let _guard = SERIAL.lock().unwrap();
    for target in [Spot, Linear] {
        let (mut l, d) = setup();
        let legacy = l.desk();
        let (mut b, a, h) = begin(&mut l, &d, target);
        let q = &h.request;
        let mut wrong = q.clone();
        wrong.limit_ticks += 1;
        assert!(b.prepare_hedge(&h, &wrong, 3000).is_err());
        assert!(b.prepare_hedge(&h, q, 20000).is_err());
        let plan = b.prepare_hedge(&h, q, 5000).unwrap();
        let u = b.hedge_record().unwrap().unwrap().used.unwrap();
        assert_eq!(u.attempt_id, plan.digest());
        assert!(b.prepare_hedge(&h, q, 3000).is_err());
        l.send(target, plan, Some(25));
        let ack = b.record_hedge().unwrap();
        assert_eq!(ack, b.record_hedge().unwrap());
        let f = fill(25, q.signed_quantity.unsigned_abs() as u32, 0, 11);
        push(&l, target, VenueMessage::Executed(f));
        assert!(b.reconcile_hedge().is_err());
        let review = b.monitor(&a, Some(quote())).unwrap();
        assert_eq!(review.net_base_atoms, 0);
        assert!(review.alerts.uncertain);
        assert!(b.reconcile_hedge().is_err());
        let pair = b.reconcile_terminal(&a).unwrap();
        assert_eq!(pair.unresolved_hedge.as_ref(), Some(&u));
        let before = l.risk.bytes();
        let x = b.reconcile_hedge().unwrap();
        assert_eq!(x.used, u);
        assert_eq!(x.end.kind, EndKind::Filled);
        assert_eq!(x.end.use_sequence, u.sequence);
        assert_eq!(
            (
                x.gross_usd_atoms,
                x.position_lots,
                x.contracts,
                x.net_base_atoms
            ),
            (300 * USD, 1_000_000, -1, 0)
        );
        assert_eq!(
            x.leg.quote_atoms,
            if target == Spot { 900 * USD } else { 910 * USD }
        );
        assert_eq!(b.snapshot().unwrap().balances, pair.balances.after);
        assert!(pair.balances.after.active.as_ref().unwrap().frozen);
        assert_eq!(
            pair.balances.after.cash_free_atoms,
            a.reservation().after.cash_free_atoms
        );
        let saved = l.risk.bytes();
        drop(b);
        assert!(legacy.recover(l.primary(), 0).is_err());
        assert_eq!(d.retained_sequence().unwrap(), x.sequence);
        assert!(d.recover(l.primary(), x.sequence + 1).is_err());
        push(&l, target, VenueMessage::Executed(f));
        let mut b = d.recover(l.primary(), x.sequence).unwrap();
        assert_eq!(b.terminal_receipt().unwrap(), Some(pair));
        assert_eq!(b.hedge_history().unwrap().receipt, Some(x.clone()));
        let risk = b.paired_risk().unwrap();
        assert_eq!(risk.net, 0);
        assert!(!risk.hedge_unresolved && risk.balances.active.unwrap().frozen);
        assert_eq!(b.reconcile_hedge().unwrap(), x);
        assert!(b.release_unsent(&a, "closed").is_err());
        assert!(b.prepare_hedge(&h, q, 1000).is_err());
        assert_eq!(l.risk.bytes(), saved);
        drop(b);
        for (i, path) in [
            l.primary().join("commands.bin"),
            l.primary().join("receipts.bin"),
            l.risk.archive.0.join("checkpoints.bin"),
        ]
        .iter()
        .enumerate()
        {
            fs::write(path, &before[i]).unwrap();
            assert!(d.recover(l.primary(), 0).is_err());
            fs::write(path, &saved[i][..saved[i].len() - 1]).unwrap();
            assert!(d.recover(l.primary(), 0).is_err());
            fs::write(path, &saved[i]).unwrap();
        }
        assert_eq!(
            d.recover(l.primary(), x.sequence)
                .unwrap()
                .reconcile_hedge()
                .unwrap(),
            x
        );
    }
}
#[test]
fn hedge_pending_plan_and_missing_claim_never_authorize_retry() {
    let _guard = SERIAL.lock().unwrap();
    let (mut l, d) = setup();
    let (mut b, a, h) = begin(&mut l, &d, Linear);
    let plan = b.prepare_hedge(&h, &h.request, 5000).unwrap();
    let pair = b.reconcile_terminal(&a).unwrap();
    let floor = pair.exposure.sequence;
    drop(b);
    let mut b = d.recover(l.primary(), floor).unwrap();
    let saved = l.risk.bytes();
    assert!(b.prepare_hedge(&h, &h.request, 1000).is_err());
    assert!(b.record_hedge().is_err());
    assert!(b.reconcile_hedge().is_err());
    let claim = l.dir(Linear).join("claims.journal");
    let empty = fs::read(&claim).unwrap();
    l.send(Linear, plan, None);
    assert!(b.reconcile_hedge().is_err());
    push(
        &l,
        Linear,
        VenueMessage::OrderRejected(OrderRejected {
            client_order_id: 1,
            reason: RejectCode::PriceOutOfBand,
        }),
    );
    let written = fs::read(&claim).unwrap();
    fs::write(&claim, empty).unwrap();
    assert!(b.reconcile_hedge().is_err());
    assert_eq!(saved, l.risk.bytes());
    fs::write(&claim, written).unwrap();
    let x = b.reconcile_hedge().unwrap();
    assert_eq!(x.end.kind, EndKind::Rejected);
    assert_eq!(x.net_base_atoms, pair.exposure.unmatched_base_atoms);
    assert_eq!(b.snapshot().unwrap().balances, pair.balances.after);
}

#[test]
fn hedge_late_partial_cancel_revalidates_all_three_histories() {
    let _guard = SERIAL.lock().unwrap();
    let (mut l, d) = setup();
    let (mut b, a, h) = begin(&mut l, &d, Spot);
    let plan = b.prepare_hedge(&h, &h.request, 5000).unwrap();
    l.send(Spot, plan, Some(44));
    b.record_hedge().unwrap();
    let path = l.dir(Spot).join("reports.journal");
    let prefix = fs::read(&path).unwrap();
    let f = fill(44, 400_000, 600_000, 44);
    push(&l, Spot, VenueMessage::Executed(f));
    let r = b.monitor(&a, Some(quote())).unwrap();
    assert_eq!(r.net_base_atoms, -6_000_000_000_000_000);
    let pair = b.reconcile_terminal(&a).unwrap();
    assert!(b.reconcile_hedge().is_err());
    drop(b);
    let partial = fs::read(&path).unwrap();
    fs::write(&path, &prefix).unwrap();
    assert!(d.recover(l.primary(), 0).is_err());
    fs::write(&path, &partial).unwrap();
    let mut b = d.recover(l.primary(), pair.exposure.sequence).unwrap();
    let late = fill(44, 200_000, 400_000, 2);
    push(&l, Spot, VenueMessage::Executed(late));
    let tail = fs::read(&path).unwrap();
    let cancel = |qty| {
        push(
            &l,
            Spot,
            VenueMessage::Canceled(Canceled {
                order_id: 44,
                reason: CancelReason::Disconnected,
                qty,
                timestamp: time(),
            }),
        )
    };
    cancel(600_000);
    assert!(b.reconcile_hedge().is_err());
    fs::write(&path, tail).unwrap();
    cancel(400_000);
    assert!(b.reconcile_hedge().is_err());
    let v = b.monitor(&a, Some(quote())).unwrap();
    assert_eq!(v.current_cents, Some(36_000));
    for name in ["spot", "linear", "hedge"] {
        let original = l.source.0.join(name);
        let missing = l.source.0.join("missing");
        fs::rename(&original, &missing).unwrap();
        assert!(b.reconcile_hedge().is_err());
        fs::rename(&missing, &original).unwrap();
    }
    let x = b.reconcile_hedge().unwrap();
    assert_eq!(
        (x.leg.filled, x.end.cancelled, x.gross_usd_atoms),
        (600_000, 400_000, 660 * USD)
    );
    assert_eq!(x.net_base_atoms, -4_000_000_000_000_000);
    assert_eq!(b.paired_risk().unwrap().net, x.net_base_atoms);
    assert_eq!(
        b.monitor(&a, Some(quote())).unwrap().net_base_atoms,
        x.net_base_atoms
    );
    push(&l, Spot, VenueMessage::Executed(late));
    assert_eq!(b.reconcile_hedge().unwrap(), x);
    fs::write(path, partial).unwrap();
    assert!(b.snapshot().is_err());
    drop(b);
    assert!(d.recover(l.primary(), 0).is_err());
}

#[test]
fn hedge_conflicting_delivery_and_wrong_order_fail_closed() {
    let _guard = SERIAL.lock().unwrap();
    for id in [22, 51] {
        let (mut l, d) = setup();
        let (mut b, a, h) = begin(&mut l, &d, Spot);
        let held = l.ids(Spot);
        assert!(b.prepare_hedge(&h, &h.request, 2000).is_err());
        drop(held);
        let plan = b.prepare_hedge(&h, &h.request, 4000).unwrap();
        l.send(Spot, plan, Some(id));
        if id == 22 {
            assert!(b.record_hedge().is_err());
            drop(b);
            assert!(d.recover(l.primary(), 0).is_err());
            continue;
        }
        let path = l.dir(Spot).join("reports.journal");
        let ack = fs::read(&path).unwrap();
        let f = fill(id, 400_000, 600_000, 9);
        push(&l, Spot, VenueMessage::Executed(f));
        assert!(b.monitor(&a, Some(quote())).is_err());
        b.record_hedge().unwrap();
        b.monitor(&a, Some(quote())).unwrap();
        let saved = l.risk.bytes();
        push(
            &l,
            Spot,
            VenueMessage::Executed(Executed {
                price: f.price - 1,
                ..f
            }),
        );
        assert!(b.monitor(&a, Some(quote())).is_err());
        drop(b);
        fs::write(path, ack).unwrap();
        push(
            &l,
            Spot,
            VenueMessage::Executed(Executed { match_id: 22, ..f }),
        );
        assert!(d.recover(l.primary(), 0).is_err());
        assert_eq!(l.risk.bytes(), saved);
    }
}

#[test]
fn hedge_process_lost_terminal_reply() {
    let _guard = SERIAL.lock().unwrap();
    use riskrt_crypto::collateral::durable::Checkpoint;
    let key = "RISKRT_TEST_HEDGE_CHILD";
    if let Ok(t) = std::env::var(key) {
        let path = |k| PathBuf::from(std::env::var_os(k).unwrap());
        let cp = Checkpoint::new(path("TEST_ARCHIVE"), 73).unwrap();
        let (c, r, route) = Lab::inputs(cp, t.parse().unwrap());
        let d = Desk::new_with_hedge(
            limits(c),
            route,
            r,
            &path("TEST_SOURCE"),
            NonZeroU16::new(9).unwrap(),
        )
        .unwrap();
        let mut b = d
            .recover(&path("TEST_PRIMARY"), d.retained_sequence().unwrap())
            .unwrap();
        b.reconcile_hedge().unwrap();
        std::process::exit(73)
    }
    let (mut l, d) = setup();
    let (mut b, a, h) = begin(&mut l, &d, Linear);
    let plan = b.prepare_hedge(&h, &h.request, 5000).unwrap();
    l.send(Linear, plan, Some(61));
    b.record_hedge().unwrap();
    push(&l, Linear, VenueMessage::Executed(fill(61, 1, 0, 23)));
    b.monitor(&a, Some(quote())).unwrap();
    let floor = b.reconcile_terminal(&a).unwrap().exposure.sequence;
    drop(b);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "hedge_process_lost_terminal_reply"])
        .env(key, a.request().proposed_at.to_string())
        .env("TEST_ARCHIVE", &l.risk.archive.0)
        .env("TEST_PRIMARY", l.primary())
        .env("TEST_SOURCE", &l.source.0)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    let saved = l.risk.bytes();
    let mut b = d.recover(l.primary(), floor + 1).unwrap();
    let receipt = b.hedge_history().unwrap().receipt.unwrap();
    assert_eq!(receipt.sequence, floor + 1);
    assert_eq!(b.reconcile_hedge().unwrap(), receipt);
    assert_eq!(l.risk.bytes(), saved);
}

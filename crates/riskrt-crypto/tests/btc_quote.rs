use riskrt_crypto::{
    Asset::{Btc, Eth},
    AssetState, Policy, ProductLimits,
    Reject::*,
    Snapshot, Units,
    approval::{ApprovalRequest, btc_quote::*},
};

fn case(t: u64) -> (Policy, Snapshot, ApprovalRequest, Quote) {
    let units = Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    };
    let cap = ProductLimits {
        units,
        max_order_lots: 81536,
        max_order_cents: 4118,
        max_position_cents: 9168,
    };
    let p = Policy {
        enabled: true,
        version: 1,
        portfolio_id: "11111111-1111-4111-8111-111111111111".into(),
        max_age_seconds: 3,
        max_price_deviation_bps: 100,
        fee_buffer_bps: 100,
        max_gross_position_cents: 10168,
        products: [(Btc, cap), (Eth, cap)].into(),
    };
    let btc = AssetState {
        units,
        position_lots: 100000,
        available_lots: 90000,
        mark_ticks: 5000000,
        mark_observed_at: t,
    };
    let eth = AssetState {
        position_lots: 1000000,
        available_lots: 0,
        mark_ticks: 100000,
        ..btc
    };
    let x = Snapshot {
        version: t,
        portfolio_id: p.portfolio_id.clone(),
        observed_at: t,
        complete_and_idle: true,
        available_usd_cents: 4040,
        assets: [(Btc, btc), (Eth, eth)].into(),
    };
    let id = ApprovalRequest {
        approval_id: "approval".into(),
        client_order_id: "client".into(),
        proposal_id: "idea".into(),
        leg_id: "paper-btc-usd-buy".into(),
        fingerprint: "a".repeat(64),
        requested_expires_at: 16,
    };
    let q = Quote {
        principal_cents: 4000,
        fee_cents: 36,
        quote_cents: 4036,
        bid_ticks: 4999999,
        ask_ticks: 5000000,
        preview_id: format!("paper-{t}"),
    };
    (p, x, id, q)
}

#[test]
fn exact_bounds_include_unavailable_inventory_and_burn_once() {
    let (p, x, id, q) = case(10);
    let (_, y, _, r) = case(11);
    let mut a = approve(&p, &x, &id, q.clone(), 10005).unwrap();
    let expected = Review {
        held_cents: 4040,
        stress_lots: 81536,
        stress_cents: 4118,
        projected_gross_cents: 10168,
        expires_ms: 14000,
    };
    assert_eq!(a.review(), expected);
    let mut other = id.clone();
    other.fingerprint = "b".repeat(64);
    assert_eq!(a.consume(&p, &y, &other, &r, 11005), Err(InvalidOrder));
    assert_eq!(a.consume(&p, &y, &id, &q, 11005), Err(InvalidOrder));
    assert_eq!(a.consume(&p, &y, &id, &r, 11005), Ok(expected));
    assert_eq!(a.consume(&p, &y, &id, &r, 11005), Err(InvalidOrder));
}

#[test]
fn order_position_gross_and_cash_limits_are_independent() {
    let (mut p, mut x, id, q) = case(10);
    let reject = |p: &Policy, x: &Snapshot| approve(p, x, &id, q.clone(), 10005).unwrap_err();
    p.max_gross_position_cents -= 1;
    assert_eq!(reject(&p, &x), GrossPositionLimit);
    p.products.get_mut(&Btc).unwrap().max_position_cents -= 1;
    assert_eq!(reject(&p, &x), PositionLimit(Btc));
    p.products.get_mut(&Btc).unwrap().max_order_cents -= 1;
    assert_eq!(reject(&p, &x), OrderNotionalLimit);
    p.products.get_mut(&Btc).unwrap().max_order_lots -= 1;
    assert_eq!(reject(&p, &x), QuantityLimit);
    x.available_usd_cents = 4039;
    assert_eq!(reject(&p, &x), InsufficientUsd);
}

#[test]
fn reject_wrong_scope_fee_math_and_unsafe_bands() {
    let (mut p, x, id, mut q) = case(10);
    let reject = |p: &Policy, q: &Quote| approve(p, &x, &id, q.clone(), 10005).unwrap_err();
    q.quote_cents = 4000;
    assert_eq!(reject(&p, &q), InvalidOrder);
    q.quote_cents = 4041;
    q.fee_cents = 41;
    assert_eq!(reject(&p, &q), InvalidOrder);
    q.fee_cents = u64::MAX;
    assert_eq!(reject(&p, &q), InvalidOrder);
    q = case(10).3;
    q.bid_ticks = 4949999;
    assert_eq!(reject(&p, &q), PriceCollar);
    p.max_price_deviation_bps = 10000;
    assert_eq!(reject(&p, &q), PriceCollar);
    p.portfolio_id = "other".into();
    assert_eq!(reject(&p, &q), WrongPortfolio);
    p.enabled = false;
    assert_eq!(reject(&p, &q), Disabled);
}

#[test]
fn earlier_expiry_wins_and_bad_identity_is_refused() {
    let (mut p, x, mut id, q) = case(10);
    let (_, y, _, r) = case(11);
    p.max_age_seconds = 20;
    assert_eq!(
        approve(&p, &x, &id, q.clone(), 10005)
            .unwrap()
            .review()
            .expires_ms,
        15005
    );
    id.requested_expires_at = 11;
    let mut a = approve(&p, &x, &id, q.clone(), 10005).unwrap();
    assert_eq!(a.consume(&p, &y, &id, &r, 11000), Err(StaleEvidence));
    id.requested_expires_at = u64::MAX;
    assert_eq!(
        approve(&p, &x, &id, q.clone(), 10005).unwrap_err(),
        ArithmeticOverflow
    );
    id.fingerprint.clear();
    assert_eq!(approve(&p, &x, &id, q, 10005).unwrap_err(), InvalidOrder);
}

#[test]
fn refresh_requires_unchanged_policy_and_holdings() {
    let (p, x, id, q) = case(10);
    let (mut changed, mut y, _, mut r) = case(11);
    let mut a = approve(&p, &x, &id, q, 10005).unwrap();
    changed.max_gross_position_cents += 1;
    assert_eq!(a.consume(&changed, &y, &id, &r, 11005), Err(InvalidPolicy));
    assert_eq!(a.consume(&p, &x, &id, &r, 11005), Err(StaleEvidence));
    y.available_usd_cents += 1;
    assert_eq!(a.consume(&p, &y, &id, &r, 11005), Err(InvalidSnapshot));
    y.available_usd_cents -= 1;
    y.assets.get_mut(&Eth).unwrap().available_lots += 1;
    assert_eq!(a.consume(&p, &y, &id, &r, 11005), Err(InvalidSnapshot));
    r.ask_ticks += 1;
    assert_eq!(a.consume(&p, &y, &id, &r, 11005), Err(InvalidOrder));
}

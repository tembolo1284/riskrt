#[path = "support/pools.rs"]
mod pools;
use pools::*;
use riskrt_crypto::basis::{BasisError, carry::CarryError};
use riskrt_crypto::collateral::*;
use riskrt_crypto::{Asset::Btc, LedgerEnvironment, USD_ATOMS_PER_CENT as C};

fn refused(o: Opening, e: Event, error: Error) {
    let mut b = Book::open(o, 1).unwrap();
    let before = b.view().clone();
    assert_eq!(b.apply(e), Err(error));
    assert_eq!(b.view(), &before);
    assert!(b.records().is_empty());
}

#[test]
fn reserve_peak_once_and_restore_every_pool() {
    let (o, e) = setup();
    let mut b = Book::open(o, 1).unwrap();
    let start = b.view().clone();
    let v = &b.apply(e.clone()).unwrap().after;
    let h = v.active.as_ref().unwrap();
    assert_eq!((h.purchase_atoms, h.fee_atoms), (90_000 * C, 900 * C));
    assert_eq!((v.cash_free_atoms, v.free_lots[&Btc]), (9_100 * C, 0));
    let s = &h.stress;
    assert_eq!(
        (s.initial_margin_cents, s.maintenance_margin_cents),
        (10_010, 5_005)
    );
    assert_eq!(
        (s.variation_loss_cents, s.funding_reserve_cents),
        (9_100, 303)
    );
    assert_eq!(v.baseline_collateral_atoms, 500 * C);
    assert_eq!(h.extra_collateral_atoms, 19_413 * C);
    assert_eq!(v.collateral_free_atoms, 87 * C);
    b.apply(release(&e)).unwrap();
    assert_eq!(
        b.view(),
        &View {
            sequence: 2,
            ..start
        }
    );
}

#[test]
fn one_atom_short_never_borrows_from_margin() {
    let (mut o, e) = setup();
    o.total_usd_atoms = 110_900 * C - 1;
    refused(o.clone(), e.clone(), Error::InsufficientCash);
    o.total_usd_atoms += 1;
    let mut b = Book::open(o, 1).unwrap();
    assert_eq!(b.apply(e).unwrap().after.cash_free_atoms, 0);
}

#[test]
fn one_cent_short_never_borrows_from_cash() {
    let (mut o, e) = setup();
    o.snapshot.collateral_cents = 19_912;
    refused(o.clone(), e.clone(), Error::InsufficientCollateral);
    o.snapshot.collateral_cents += 1;
    let mut b = Book::open(o, 1).unwrap();
    assert_eq!(b.apply(e).unwrap().after.collateral_free_atoms, 0);
}

fn sale() -> (Opening, Event) {
    let (mut o, mut e) = setup();
    let spot = o.snapshot.spot.get_mut(&Btc).unwrap();
    spot.position_lots = 1_000_000;
    spot.available_lots = 1_000_000;
    e.package.change.spot_lots_delta = -1_000_000;
    e.package.change.contracts_delta = 1;
    o.basis_limits.max_abs_net_delta_cents = 180_000;
    (o, e)
}

#[test]
fn sale_holds_settled_inventory_and_fee_without_proceeds() {
    let (o, e) = sale();
    let mut b = Book::open(o, 1).unwrap();
    let v = &b.apply(e.clone()).unwrap().after;
    assert_eq!((v.free_lots[&Btc], v.cash_free_atoms), (0, 99_100 * C));
    assert_eq!(v.active.as_ref().unwrap().sell_lots, 1_000_000);
    b.apply(release(&e)).unwrap();
    assert_eq!(b.view().free_lots[&Btc], 1_000_000);
}

#[test]
fn unsettled_inventory_cannot_be_sold() {
    let (mut o, e) = sale();
    o.snapshot.spot.get_mut(&Btc).unwrap().available_lots -= 1;
    refused(
        o,
        e,
        Error::Review(CarryError::Basis(BasisError::InsufficientSpot)),
    );
}

#[test]
fn closing_projection_never_unlocks_existing_margin() {
    let (mut o, e) = sale();
    o.snapshot
        .linear
        .get_mut(&e.package.change.instrument_id)
        .unwrap()
        .position
        .contracts = -1;
    let mut b = Book::open(o, 1).unwrap();
    assert_eq!(b.view().baseline_collateral_atoms, 19_913 * C);
    let v = &b.apply(e.clone()).unwrap().after;
    assert_eq!(v.active.as_ref().unwrap().extra_collateral_atoms, 0);
    b.apply(release(&e)).unwrap();
    assert_eq!(b.view().collateral_free_atoms, 87 * C);
}

#[test]
fn invalid_capital_and_overflow_reject_at_open() {
    let (mut o, _) = setup();
    o.total_usd_atoms = 20_000 * C - 1;
    assert_eq!(
        Book::open(o.clone(), 1).unwrap_err(),
        Error::InsufficientCash
    );
    o.snapshot.collateral_cents = u128::MAX;
    assert_eq!(Book::open(o.clone(), 1).unwrap_err(), Error::Overflow);
    o.snapshot.collateral_cents = 499;
    assert_eq!(Book::open(o, 1).unwrap_err(), Error::InsufficientCollateral);
}

#[test]
fn venue_account_and_live_environment_fail_closed() {
    let (mut o, mut e) = setup();
    e.package.scope.account_id.push('2');
    refused(o.clone(), e, Error::Scope);
    o.scope.environment = LedgerEnvironment::Live;
    assert_eq!(Book::open(o.clone(), 1).unwrap_err(), Error::Scope);
    o.scope.environment = LedgerEnvironment::Paper;
    o.scope.venue = "foreign".into();
    assert_eq!(Book::open(o, 1).unwrap_err(), Error::Scope);
}

#[test]
fn reject_stale_versions_prices_and_worst_endpoint_breaches() {
    let (mut o, mut e) = setup();
    e.package.snapshot_version += 1;
    refused(o.clone(), e.clone(), Error::Version);
    e.package.snapshot_version -= 1;
    e.package.spot_limit_ticks = 9_090_001;
    refused(o.clone(), e.clone(), Error::Price);
    e.package.spot_limit_ticks = 9_000_000;
    o.limits.max_funding_reserve_cents = 302;
    refused(o, e, Error::Limits);
}

#[test]
fn one_satoshi_rounds_up_and_never_creates_free_inventory() {
    let (o, mut e) = setup();
    e.package.change.spot_lots_delta = 1;
    let mut b = Book::open(o, 1).unwrap();
    let v = &b.apply(e).unwrap().after;
    let h = v.active.as_ref().unwrap();
    assert_eq!(
        (h.purchase_atoms, h.fee_atoms, v.free_lots[&Btc]),
        (C, C, 0)
    );
}

#[test]
fn stale_incomplete_and_unvalidated_inputs_fail_before_open() {
    let (o, _) = setup();
    let mut bad = o.clone();
    bad.snapshot.complete_and_idle = false;
    assert!(Book::open(bad, 1).is_err());
    let mut bad = o.clone();
    bad.snapshot.observed_at -= 6;
    assert!(Book::open(bad, 1).is_err());
    let mut bad = o.clone();
    bad.rates.clear();
    assert_eq!(
        Book::open(bad, 1).unwrap_err(),
        Error::Review(CarryError::Basis(BasisError::InvalidMargin))
    );
    let mut bad = o.clone();
    bad.scenarios[0].linear_bps.clear();
    assert_eq!(
        Book::open(bad, 1).unwrap_err(),
        Error::Review(CarryError::Basis(BasisError::InvalidScenario))
    );
    let mut bad = o;
    bad.plan.funding.clear();
    assert_eq!(
        Book::open(bad, 1).unwrap_err(),
        Error::Review(CarryError::InvalidFunding)
    );
}

#[test]
fn funding_credits_never_pay_for_margin_or_spot() {
    let (mut o, e) = setup();
    o.plan
        .funding
        .get_mut(&e.package.change.instrument_id)
        .unwrap()
        .rates_ppm
        .fill(1_000);
    let mut b = Book::open(o, 1).unwrap();
    let v = &b.apply(e).unwrap().after;
    assert_eq!(v.active.as_ref().unwrap().stress.funding_reserve_cents, 0);
    assert_eq!(
        (v.cash_free_atoms, v.collateral_free_atoms),
        (9_100 * C, 390 * C)
    );
}

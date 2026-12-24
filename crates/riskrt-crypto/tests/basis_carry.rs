#[path = "support/carry.rs"]
mod support;

use riskrt_crypto::basis::carry::*;

use riskrt_crypto::{Asset, LinearContractKind, Reject};

#[test]
fn short_receives_positive_funding() {
    let f = support::fixture(1_000);

    let report = f.review().unwrap();

    let both = &report.phases[3].carry;

    assert_eq!(both.funding_credit_cents, 273);

    assert_eq!(both.funding_debit_cents, 0);

    assert_eq!(both.financing_debit_cents, 25);

    assert_eq!(both.net_carry_cents, 248);

    assert_eq!(both.funding.values().next().unwrap().events, 3,);

    assert_eq!(report.phases[0].carry.net_carry_cents, 0,);

    assert_eq!(report.phases[1].carry.net_carry_cents, -25,);

    assert_eq!(report.phases[2].carry.net_carry_cents, 273,);
}

#[test]
fn short_pays_negative_funding() {
    let f = support::fixture(-1_000);

    let report = f.review().unwrap();

    let both = &report.phases[3].carry;

    assert_eq!(both.funding_debit_cents, 273);

    assert_eq!(both.funding_credit_cents, 0);

    assert_eq!(both.gross_debit_cents, 298);

    assert_eq!(both.net_carry_cents, -298);
}

#[test]
fn long_pays_positive_funding() {
    let mut f = support::fixture(1_000);

    f.base
        .snapshot
        .linear
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .position
        .contracts = 1;

    let result = estimate_carry(&f.base.universe, &f.base.snapshot, &f.plan, f.base.now).unwrap();

    assert_eq!(result.funding_debit_cents, 273);

    assert_eq!(result.net_carry_cents, -273);
}

#[test]
fn funding_fractional_cent_rounding_per_event() {
    let credit = support::fixture(1).review().unwrap();

    assert_eq!(credit.phases[3].carry.funding_credit_cents, 0,);

    let debit = support::fixture(-1).review().unwrap();

    assert_eq!(debit.phases[3].carry.funding_debit_cents, 3,);
}

#[test]
fn mixed_rates_keep_separate_debits_and_credits() {
    let mut f = support::fixture(1_000);

    f.plan
        .funding
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .rates_ppm = vec![1_000, -1_000, 0];

    let both = &f.review().unwrap().phases[3].carry;

    assert_eq!(both.funding_credit_cents, 91);

    assert_eq!(both.funding_debit_cents, 91);

    assert_eq!(both.net_carry_cents, -25);
}

#[test]
fn rejects_missing_funding_event_and_extra_event() {
    let mut f = support::fixture(1_000);

    f.plan
        .funding
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .rates_ppm
        .pop();

    assert_eq!(f.review(), Err(CarryError::InvalidFunding),);

    let mut f = support::fixture(1_000);

    f.plan
        .funding
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .rates_ppm
        .push(0);

    assert_eq!(f.review(), Err(CarryError::InvalidFunding),);
}

#[test]
fn zero_events_when_next_funding_is_beyond_end() {
    let mut f = support::fixture(1_000);

    f.plan.end_at = f.base.now + 100;

    f.plan
        .funding
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .rates_ppm
        .clear();

    let report = f.review().unwrap();

    assert_eq!(report.phases[3].carry.funding_credit_cents, 0,);

    assert_eq!(report.phases[3].carry.financing_debit_cents, 1,);
}

#[test]
fn rejects_funding_event_at_start() {
    let mut f = support::fixture(1_000);

    f.plan
        .funding
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .first_at = f.base.now;

    assert_eq!(f.review(), Err(CarryError::InvalidFunding),);
}

#[test]
fn stale_and_future_forecasts_rejected() {
    let mut f = support::fixture(1_000);

    f.plan
        .funding
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .observed_at = f.base.now - 6;

    assert_eq!(f.review(), Err(CarryError::Risk(Reject::StaleEvidence,)),);

    let mut f = support::fixture(1_000);

    f.plan.financing.get_mut(&Asset::Btc).unwrap().observed_at = f.base.now + 1;

    assert_eq!(f.review(), Err(CarryError::Risk(Reject::FutureEvidence,)),);
}

#[test]
fn forecast_expiry_tightens_report_validity() {
    let mut f = support::fixture(1_000);

    f.plan.financing.get_mut(&Asset::Btc).unwrap().observed_at = f.base.now - 5;

    assert_eq!(f.review().unwrap().valid_until, f.base.now + 1,);
}

#[test]
fn dated_contracts_cannot_cross_expiry_or_have_funding_schedule() {
    let mut f = support::fixture(1_000);

    f.base
        .universe
        .linear
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .kind = LinearContractKind::Dated {
        expires_at: f.plan.end_at,
    };

    assert_eq!(f.review(), Err(CarryError::InvalidFunding),);

    f.plan.funding.clear();

    assert_eq!(f.review(), Err(CarryError::DatedExpiry),);

    f.base
        .universe
        .linear
        .get_mut(&f.base.change.instrument_id)
        .unwrap()
        .kind = LinearContractKind::Dated {
        expires_at: f.plan.end_at + 1,
    };

    let report = f.review().unwrap();

    assert_eq!(report.phases[3].carry.funding_debit_cents, 0,);

    assert_eq!(report.phases[3].carry.financing_debit_cents, 25,);
}

#[test]
fn rejects_horizon_and_rates_out_of_bounds() {
    let mut f = support::fixture(1_000);

    f.plan.end_at = f.plan.start_at;

    assert_eq!(f.review(), Err(CarryError::InvalidHorizon),);

    let f = support::fixture(1_000_001);

    assert_eq!(f.review(), Err(CarryError::InvalidFunding),);

    let mut f = support::fixture(1_000);

    f.plan.financing.get_mut(&Asset::Btc).unwrap().annual_ppm = 1_000_001;

    assert_eq!(f.review(), Err(CarryError::InvalidFinancing),);
}

#[test]
fn every_perpetual_requires_an_explicit_schedule() {
    let mut f = support::fixture(0);

    f.plan.funding.clear();

    assert_eq!(f.review(), Err(CarryError::InvalidFunding),);
}

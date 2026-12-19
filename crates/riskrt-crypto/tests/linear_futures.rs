use riskrt_crypto::{
    Asset, LinearContractKind, LinearContractSpec, LinearInstrumentId, LinearMark, LinearPosition,
    LinearRiskError, Reject, Units, marked_linear_exposure,
};

const NOW: u64 = 1_000;

const MAX_AGE: u64 = 10;

/// Illustrative contract:
///
/// - 0.001 BTC per contract.
/// - USD 0.50 per price tick.
const BTC_UNITS: Units = Units {
    quantity_atoms: 1,

    quantity_scale: 3,

    price_atoms: 50,

    price_scale: 2,
};

fn fixture(
    kind: LinearContractKind,
    contracts: i64,
) -> (LinearContractSpec, LinearPosition, LinearMark) {
    let instrument_id = LinearInstrumentId::new("synthetic-venue", "BTC-LINEAR-FUTURE");

    let spec = LinearContractSpec {
        instrument_id: instrument_id.clone(),

        asset: Asset::Btc,

        kind,

        units: BTC_UNITS,
    };

    let position = LinearPosition {
        instrument_id: instrument_id.clone(),

        units: BTC_UNITS,

        contracts,
    };

    // 180,000 price ticks * USD 0.50
    // = USD 90,000 per BTC.

    let mark = LinearMark {
        instrument_id,

        units: BTC_UNITS,

        mark_ticks: 180_000,

        observed_at: NOW - 1,
    };

    (spec, position, mark)
}

fn perpetual_fixture(contracts: i64) -> (LinearContractSpec, LinearPosition, LinearMark) {
    fixture(LinearContractKind::Perpetual, contracts)
}

#[test]
fn calculates_exact_long_futures_exposure() {
    let (spec, position, mark) = perpetual_fixture(10);

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    // Ten contracts * 0.001 BTC = 0.01 BTC.
    //
    // 0.01 BTC * USD 90,000 = USD 900.

    assert_eq!(exposure.contracts, 10);

    assert_eq!(exposure.signed_base_atoms, 10);

    assert_eq!(exposure.base_scale, 3);

    assert_eq!(exposure.gross_notional_cents, 90_000);

    assert_eq!(exposure.signed_notional_cents, 90_000);

    assert!(exposure.is_long());

    assert!(!exposure.is_short());

    assert!(!exposure.is_flat());
}

#[test]
fn calculates_exact_short_futures_exposure() {
    let (spec, position, mark) = perpetual_fixture(-10);

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    assert_eq!(exposure.contracts, -10);

    assert_eq!(exposure.signed_base_atoms, -10);

    assert_eq!(exposure.gross_notional_cents, 90_000);

    assert_eq!(exposure.signed_notional_cents, -90_000);

    assert!(exposure.is_short());

    assert!(!exposure.is_long());
}

#[test]
fn flat_position_has_zero_exposure() {
    let (spec, position, mark) = perpetual_fixture(0);

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    assert!(exposure.is_flat());

    assert_eq!(exposure.signed_base_atoms, 0);

    assert_eq!(exposure.gross_notional_cents, 0);

    assert_eq!(exposure.signed_notional_cents, 0);
}

#[test]
fn supports_non_unit_eth_contract_multiplier() {
    let (mut spec, mut position, mut mark) = perpetual_fixture(3);

    let units = Units {
        quantity_atoms: 10,

        quantity_scale: 2,

        price_atoms: 5,

        price_scale: 2,
    };

    let instrument_id = LinearInstrumentId::new("synthetic-venue", "ETH-PERPETUAL");

    spec.asset = Asset::Eth;

    spec.instrument_id = instrument_id.clone();

    position.instrument_id = instrument_id.clone();

    mark.instrument_id = instrument_id;

    spec.units = units;

    position.units = units;

    mark.units = units;

    // 60,000 * USD 0.05 = USD 3,000 per ETH.

    mark.mark_ticks = 60_000;

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    // Three contracts * 0.10 ETH = 0.30 ETH.
    //
    // 0.30 ETH * USD 3,000 = USD 900.

    assert_eq!(exposure.asset, Asset::Eth);

    assert_eq!(exposure.signed_base_atoms, 30);

    assert_eq!(exposure.base_scale, 2);

    assert_eq!(exposure.gross_notional_cents, 90_000);
}

#[test]
fn supports_sol_contract_multiplier_greater_than_one() {
    let (mut spec, mut position, mut mark) = perpetual_fixture(-2);

    let units = Units {
        quantity_atoms: 5,

        quantity_scale: 0,

        price_atoms: 1,

        price_scale: 2,
    };

    let instrument_id = LinearInstrumentId::new("synthetic-venue", "SOL-PERPETUAL");

    spec.asset = Asset::Sol;

    spec.instrument_id = instrument_id.clone();

    position.instrument_id = instrument_id.clone();

    mark.instrument_id = instrument_id;

    spec.units = units;

    position.units = units;

    mark.units = units;

    mark.mark_ticks = 15_000;

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    // -2 contracts * 5 SOL = -10 SOL.
    //
    // -10 SOL * USD 150 = -USD 1,500.

    assert_eq!(exposure.asset, Asset::Sol);

    assert_eq!(exposure.signed_base_atoms, -10);

    assert_eq!(exposure.gross_notional_cents, 150_000);

    assert_eq!(exposure.signed_notional_cents, -150_000);
}

#[test]
fn fractional_cent_magnitude_rounds_up() {
    let (mut spec, mut position, mut mark) = perpetual_fixture(-1);

    let units = Units {
        quantity_atoms: 1,

        quantity_scale: 8,

        price_atoms: 1,

        price_scale: 2,
    };

    spec.units = units;

    position.units = units;

    mark.units = units;

    mark.mark_ticks = 1;

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    assert_eq!(exposure.gross_notional_cents, 1);

    assert_eq!(exposure.signed_notional_cents, -1);
}

#[test]
fn handles_minimum_signed_contract_quantity() {
    let (mut spec, mut position, mut mark) = perpetual_fixture(i64::MIN);

    let units = Units {
        quantity_atoms: 1,

        quantity_scale: 18,

        price_atoms: 1,

        price_scale: 2,
    };

    spec.units = units;

    position.units = units;

    mark.units = units;

    mark.mark_ticks = 1;

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    assert_eq!(exposure.signed_base_atoms, i128::from(i64::MIN));

    assert_eq!(exposure.gross_notional_cents, 10);

    assert_eq!(exposure.signed_notional_cents, -10);

    assert!(exposure.is_short());
}

#[test]
fn distinguishes_dated_and_perpetual_contracts() {
    let (dated, _, _) = fixture(
        LinearContractKind::Dated {
            expires_at: NOW + 60,
        },
        10,
    );

    let (perpetual, _, _) = perpetual_fixture(10);

    assert_eq!(dated.kind.expires_at(), Some(NOW + 60));

    assert_eq!(perpetual.kind.expires_at(), None);

    assert_ne!(dated.kind, perpetual.kind);
}

#[test]
fn dated_contract_caps_evidence_expiry() {
    let (spec, position, mark) = fixture(
        LinearContractKind::Dated {
            expires_at: NOW + 5,
        },
        10,
    );

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    assert_eq!(exposure.valid_until, NOW + 5);

    assert!(!exposure.is_expired(NOW + 4));

    assert!(exposure.is_expired(NOW + 5));
}

#[test]
fn rejects_contract_at_or_after_expiry() {
    let (spec, position, mark) = fixture(LinearContractKind::Dated { expires_at: NOW }, 10);

    for now in [NOW, NOW + 1] {
        assert_eq!(
            marked_linear_exposure(&spec, &position, &mark, now, MAX_AGE,),
            Err(LinearRiskError::ContractExpired)
        );
    }
}

#[test]
fn rejects_mismatched_position_identity() {
    let (spec, mut position, mark) = perpetual_fixture(10);

    position.instrument_id = LinearInstrumentId::new("different-venue", "BTC-LINEAR-FUTURE");

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::InstrumentMismatch)
    );
}

#[test]
fn rejects_mismatched_mark_identity() {
    let (spec, position, mut mark) = perpetual_fixture(10);

    mark.instrument_id = LinearInstrumentId::new("synthetic-venue", "BTC-DIFFERENT-CONTRACT");

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::InstrumentMismatch)
    );
}

#[test]
fn rejects_position_multiplier_mismatch() {
    let (spec, mut position, mark) = perpetual_fixture(10);

    position.units.quantity_atoms = 2;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::UnitsMismatch)
    );
}

#[test]
fn rejects_mark_price_increment_mismatch() {
    let (spec, position, mut mark) = perpetual_fixture(10);

    mark.units.price_atoms = 1;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::UnitsMismatch)
    );
}

#[test]
fn rejects_zero_mark() {
    let (spec, position, mut mark) = perpetual_fixture(10);

    mark.mark_ticks = 0;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::InvalidMark)
    );
}

#[test]
fn rejects_stale_and_future_marks() {
    let (spec, position, mut mark) = perpetual_fixture(10);

    mark.observed_at = NOW - MAX_AGE - 1;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::Risk(Reject::StaleEvidence))
    );

    mark.observed_at = NOW + 1;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::Risk(Reject::FutureEvidence))
    );
}

#[test]
fn accepts_mark_at_exact_freshness_boundary() {
    let (spec, position, mut mark) = perpetual_fixture(10);

    mark.observed_at = NOW - MAX_AGE;

    let exposure = marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE).unwrap();

    assert_eq!(exposure.valid_until, NOW + 1);

    assert!(!exposure.is_expired(NOW));

    assert!(exposure.is_expired(NOW + 1));
}

#[test]
fn requires_valid_mark_even_for_flat_position() {
    let (spec, position, mut mark) = perpetual_fixture(0);

    mark.observed_at = NOW - MAX_AGE - 1;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::Risk(Reject::StaleEvidence))
    );
}

#[test]
fn rejects_zero_maximum_evidence_age() {
    let (spec, position, mark) = perpetual_fixture(10);

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, 0,),
        Err(LinearRiskError::InvalidEvidenceAge)
    );
}

#[test]
fn rejects_invalid_contract_specifications() {
    let (mut spec, position, mark) = perpetual_fixture(10);

    spec.units.quantity_atoms = 0;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::InvalidContract)
    );

    spec.units = BTC_UNITS;

    spec.instrument_id.venue.clear();

    assert_eq!(spec.validate(), Err(LinearRiskError::InvalidContract));

    spec.instrument_id = position.instrument_id.clone();

    spec.kind = LinearContractKind::Dated { expires_at: 0 };

    assert_eq!(spec.validate(), Err(LinearRiskError::InvalidContract));
}

#[test]
fn rejects_arithmetic_overflow() {
    let (mut spec, mut position, mut mark) = perpetual_fixture(i64::MAX);

    let units = Units {
        quantity_atoms: u64::MAX,

        quantity_scale: 0,

        price_atoms: u64::MAX,

        price_scale: 0,
    };

    spec.units = units;

    position.units = units;

    mark.units = units;

    mark.mark_ticks = u64::MAX;

    assert_eq!(
        marked_linear_exposure(&spec, &position, &mark, NOW, MAX_AGE,),
        Err(LinearRiskError::Risk(Reject::ArithmeticOverflow))
    );
}

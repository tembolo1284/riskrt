use std::collections::BTreeMap;

use riskrt_crypto::basis::{
    BasisChange,
    BasisLimits,
    BasisSnapshot,
    BasisUniverse,
    LinearHolding,
    MarginRate,
    StressScenario,
};

use riskrt_crypto::{
    Asset,
    AssetState,
    LinearContractKind,
    LinearContractSpec,
    LinearInstrumentId,
    LinearMark,
    LinearPosition,
    Units,
};

pub struct Fixture {
    pub universe: BasisUniverse,

    pub snapshot: BasisSnapshot,

    pub change: BasisChange,

    pub scenarios: Vec<StressScenario>,

    pub rates: BTreeMap<
        LinearInstrumentId,
        MarginRate,
    >,

    pub limits: BasisLimits,

    pub now: u64,
}

pub fn fixture() -> Fixture {
    let now = 1_000;

    let id = LinearInstrumentId::new(
        "synthetic-paper",

        "BTC-DATED",
    );

    let spot_units = Units {
        quantity_atoms: 1,

        quantity_scale: 8,

        price_atoms: 1,

        price_scale: 2,
    };

    let contract_units = Units {
        quantity_atoms: 1,

        quantity_scale: 2,

        price_atoms: 1,

        price_scale: 2,
    };

    let universe = BasisUniverse {
        version: 1,

        portfolio_id: "basis-paper".into(),

        max_age_seconds: 5,

        spot: BTreeMap::from([
            (Asset::Btc, spot_units),
        ]),

        linear: BTreeMap::from([(
            id.clone(),

            LinearContractSpec {
                instrument_id: id.clone(),

                asset: Asset::Btc,

                kind: LinearContractKind::Dated {
                    expires_at: 2_000,
                },

                units: contract_units,
            },
        )]),
    };

    let snapshot = BasisSnapshot {
        portfolio_id: universe.portfolio_id.clone(),

        version: 1,

        observed_at: now,

        complete_and_idle: true,

        collateral_cents: 20_000,

        spot: BTreeMap::from([(
            Asset::Btc,

            AssetState {
                units: spot_units,

                position_lots: 0,

                available_lots: 0,

                mark_ticks: 9_000_000,

                mark_observed_at: now,
            },
        )]),

        linear: BTreeMap::from([(
            id.clone(),

            LinearHolding {
                position: LinearPosition {
                    instrument_id: id.clone(),

                    units: contract_units,

                    contracts: 0,
                },

                mark: LinearMark {
                    instrument_id: id.clone(),

                    units: contract_units,

                    mark_ticks: 9_100_000,

                    observed_at: now,
                },
            },
        )]),
    };

    let scenario =
        |name: &str, spot_bps, linear_bps| {
            StressScenario {
                name: name.into(),

                spot_bps: BTreeMap::from([
                    (Asset::Btc, spot_bps),
                ]),

                linear_bps: BTreeMap::from([
                    (id.clone(), linear_bps),
                ]),
            }
        };

    Fixture {
        universe,

        snapshot,

        change: BasisChange {
            asset: Asset::Btc,

            instrument_id: id.clone(),

            spot_lots_delta: 1_000_000,

            contracts_delta: -1,
        },

        scenarios: vec![
            scenario(
                "parallel-up",

                1_000,

                1_000,
            ),

            scenario(
                "parallel-down",

                -1_000,

                -1_000,
            ),

            scenario(
                "adverse-basis",

                -1_000,

                1_000,
            ),
        ],

        rates: BTreeMap::from([(
            id,

            MarginRate {
                initial_bps: 1_000,

                maintenance_bps: 500,
            },
        )]),

        limits: BasisLimits {
            max_gross_cents: 181_000,

            max_abs_net_delta_cents: 90_000,

            max_stress_loss_cents: 18_100,

            max_initial_margin_cents: 9_100,
        },

        now,
    }
}

#[path = "basis.rs"]
mod basis;

use riskrt_crypto::basis::carry::*;

use riskrt_crypto::{Asset, LinearContractKind, LinearInstrumentId};

use std::collections::BTreeMap;

pub struct Fixture {
    pub base: basis::Fixture,

    pub plan: CarryPlan,

    pub limits: CarryLimits,
}

pub fn fixture(rate_ppm: i32) -> Fixture {
    let mut base = basis::fixture();

    let old = base.change.instrument_id.clone();

    let id = LinearInstrumentId::new("synthetic-paper", "BTC-PERP");

    // --------------------------------------------------
    // Replace the dated contract with a perpetual.
    // --------------------------------------------------

    let mut contract = base.universe.linear.remove(&old).unwrap();

    contract.instrument_id = id.clone();

    contract.kind = LinearContractKind::Perpetual;

    base.universe.linear.insert(id.clone(), contract);

    let mut holding = base.snapshot.linear.remove(&old).unwrap();

    holding.position.instrument_id = id.clone();

    holding.mark.instrument_id = id.clone();

    base.snapshot.linear.insert(id.clone(), holding);

    for scenario in &mut base.scenarios {
        let shock = scenario.linear_bps.remove(&old).unwrap();

        scenario.linear_bps.insert(id.clone(), shock);
    }

    let rate = base.rates.remove(&old).unwrap();

    base.rates.insert(id.clone(), rate);

    base.change.instrument_id = id.clone();

    // --------------------------------------------------
    // Configure one day of carry with three
    // eight-hour funding events.
    // --------------------------------------------------

    let now = base.now;

    let plan = CarryPlan {
        start_at: now,

        end_at: now + 86_400,

        funding: BTreeMap::from([(
            id,
            FundingSchedule {
                observed_at: now,

                first_at: now + 28_800,

                interval_seconds: 28_800,

                rates_ppm: vec![rate_ppm; 3],
            },
        )]),

        financing: BTreeMap::from([(
            Asset::Btc,
            FinancingRate {
                observed_at: now,

                annual_ppm: 100_000,
            },
        )]),
    };

    Fixture {
        base,

        plan,

        limits: CarryLimits {
            max_financing_debit_cents: 25,

            max_funding_reserve_cents: 303,

            max_gross_carry_debit_cents: 328,

            max_stressed_initial_required_cents: 19_913,

            collateral_buffer_cents: 500,
        },
    }
}

impl Fixture {
    pub fn review(&self) -> CarryResult<CarryPackageReport> {
        review_carry_package(
            &self.base.universe,
            &self.base.snapshot,
            &CarryReviewSpec {
                change: &self.base.change,

                scenarios: &self.base.scenarios,

                rates: &self.base.rates,

                basis_limits: &self.base.limits,

                plan: &self.plan,

                limits: &self.limits,
            },
            self.base.now,
        )
    }
}

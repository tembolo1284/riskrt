#[path = "carry.rs"]
mod carry;

use riskrt_crypto::collateral::*;
use riskrt_crypto::{LedgerEnvironment, LedgerScope, USD_ATOMS_PER_CENT as C};

pub fn setup() -> (Opening, Event) {
    let f = carry::fixture(-1_000);
    assert!(f.review().unwrap().all_within_limits);
    let b = f.base;
    let scope = LedgerScope {
        environment: LedgerEnvironment::Paper,
        venue: b.change.instrument_id.venue.clone(),
        portfolio_id: b.universe.portfolio_id.clone(),
        account_id: "account-1".into(),
    };
    let package = Package {
        scope: scope.clone(),
        id: "basis-1".into(),
        universe_version: b.universe.version,
        snapshot_version: b.snapshot.version,
        change: b.change,
        spot_limit_ticks: 9_000_000,
    };
    let opening = Opening {
        scope,
        total_usd_atoms: 120_000 * C,
        fee_bps: 100,
        collar_bps: 100,
        universe: b.universe,
        snapshot: b.snapshot,
        scenarios: b.scenarios,
        rates: b.rates,
        basis_limits: b.limits,
        plan: f.plan,
        limits: f.limits,
    };
    (
        opening,
        Event {
            sequence: 1,
            at: b.now,
            package,
            action: Action::Reserve,
        },
    )
}

pub fn release(e: &Event) -> Event {
    Event {
        sequence: e.sequence + 1,
        action: Action::ReleaseUnsent("paper-proof-1".into()),
        ..e.clone()
    }
}

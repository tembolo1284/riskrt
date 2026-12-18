//! Shared synthetic fixtures for offline durable
//! integration tests and examples.

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroU64;
use std::path::PathBuf;

use std::sync::atomic::{AtomicU64, Ordering};

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::ExecutionLimits;

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Snapshot, Units};

use riskrt_crypto::approval::{ApprovalRecord, TerminalOutcome};

use riskrt_crypto::event::OwnedTerminalEvidence;

use riskrt_pauli::{ReviewContext, ReviewPurpose};

use riskrt_pauli::durable::{DurableError, DurableReservation, DurableReviewer};

pub const NOW: u64 = 1_000;

pub const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const UNITS: Units = Units {
    quantity_atoms: 1,

    quantity_scale: 8,

    price_atoms: 1,

    price_scale: 2,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

pub struct TempJournal {
    directory: PathBuf,
}

impl TempJournal {
    pub fn new() -> Self {
        loop {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let directory = std::env::temp_dir()
                .join(format!("riskrt-pauli-durable-{}-{id}", std::process::id(),));

            match fs::create_dir(&directory) {
                Ok(()) => {
                    return Self { directory };
                }

                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(error) => {
                    panic!("could not create temporary directory: {error}");
                }
            }
        }
    }

    pub fn path(&self) -> PathBuf {
        self.directory.join("approval.riskj")
    }
}

impl Drop for TempJournal {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub fn approval_id(number: u64) -> ClientOrderId {
    ClientOrderId::new(format!("approval-{number}")).unwrap()
}

pub fn intent(number: u64, lots: u64) -> OrderIntent {
    let instrument_id = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

    let instrument = InstrumentSpec::new(
        instrument_id.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    let identity =
        ExecutionIdentity::new(&format!("proposal-{number}"), "spot-leg", PORTFOLIO).unwrap();

    let order = NewOrder::new(
        ClientOrderId::new(format!("order-{number}")).unwrap(),
        instrument_id,
        Side::Buy,
        Quantity::new(lots).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    );

    OrderIntent::new(identity, order, instrument, true).unwrap()
}

pub fn fixture() -> (Policy, Snapshot) {
    let policy = Policy {
        enabled: true,

        version: 1,

        portfolio_id: PORTFOLIO.to_owned(),

        max_age_seconds: 10,

        max_price_deviation_bps: 100,

        fee_buffer_bps: 100,

        max_gross_position_cents: 1_000,

        products: BTreeMap::from([(
            Asset::Btc,
            ProductLimits {
                units: UNITS,

                max_order_lots: 10_000,

                max_order_cents: 900,

                max_position_cents: 1_000,
            },
        )]),
    };

    let snapshot = Snapshot {
        version: 1,

        portfolio_id: PORTFOLIO.to_owned(),

        observed_at: NOW,

        complete_and_idle: true,

        available_usd_cents: 1_000,

        assets: BTreeMap::from([(
            Asset::Btc,
            AssetState {
                units: UNITS,

                position_lots: 0,

                available_lots: 0,

                mark_ticks: 9_000_000,

                mark_observed_at: NOW,
            },
        )]),
    };

    (policy, snapshot)
}

pub fn limits(max_cents: u64) -> ExecutionLimits {
    ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(max_cents).unwrap(),
        2,
    )
    .unwrap()
}

pub fn context(proposal: &str) -> ReviewContext<'_> {
    ReviewContext {
        purpose: ReviewPurpose::StandaloneSpot,

        proposal_id: proposal,

        leg_id: "spot-leg",

        valid_until: NOW + 60,

        approval_ttl_seconds: 30,
    }
}

pub fn reserve(
    reviewer: &mut DurableReviewer,
    policy: &Policy,
    snapshot: &Snapshot,
    intent: &OrderIntent,
    number: u64,
    now: u64,
) -> Result<DurableReservation, DurableError> {
    let proposal = format!("proposal-{number}");

    reviewer.reserve(
        policy,
        snapshot,
        context(&proposal),
        intent,
        approval_id(number),
        now,
    )
}

/// Synthetic filled portfolio after a $9.00 purchase
/// and $0.09 assumed fees.
pub fn filled_snapshot(original: &Snapshot) -> Snapshot {
    let mut snapshot = original.clone();

    snapshot.version += 1;

    snapshot.observed_at = NOW + 3;

    snapshot.available_usd_cents = 91;

    let btc = snapshot.assets.get_mut(&Asset::Btc).unwrap();

    btc.position_lots = 10_000;

    btc.available_lots = 10_000;

    btc.mark_observed_at = NOW + 3;

    snapshot
}

pub fn filled_evidence(record: &ApprovalRecord) -> OwnedTerminalEvidence {
    OwnedTerminalEvidence {
        client_order_id: record.client_order_id().to_owned(),

        fingerprint: record.fingerprint().to_owned(),

        outcome: TerminalOutcome::Filled,

        terminal_at: NOW + 2,
    }
}

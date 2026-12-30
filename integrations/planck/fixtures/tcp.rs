//! Shared synthetic TCP integration fixture.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    CancelClaims, ClientIds, OrderRegistry, PaperClaims, PlanckAdapter, ReportCursor,
    ReportJournal, SymbolBinding,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

use riskrt_crypto::{Asset, Policy, ProductLimits, Units};

use riskrt_crypto::ledger::{USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR};

use riskrt_crypto::ledger::durable::LedgerGenesis;

use riskrt_crypto::ledger::durable::paper::{
    MarketEvidence, MarketMark, PaperAdmission, PaperCoordinator, PaperGenesis,
};

use riskrt_planck::{OrderCorrelation, ReportClock, admit_registered, risk_scope};

use riskrt_planck::gate::{RiskOrderRef, unix_millis};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub const APPROVAL_ID: &str = "tcp-risk-approval-001";

pub const WIRE_ID: u64 = 1;

pub const VENUE_ORDER_ID: u64 = 55;

pub const LOTS: u32 = 100_000;

pub const FILL_LOTS: u32 = 40_000;

pub const PRICE_TICKS: i32 = 5_000_000;

pub const OPEN_LOTS: u32 = LOTS - FILL_LOTS;

pub const TOKEN: u64 = 12345;

// This identity is only used by the disposable local TCP fixture.
pub const VENUE: planck_wire::VenueId = planck_wire::VenueId {
    history_high: 0,
    history_low: 1,
    generation: 1,
};

pub const INITIAL_CASH: u128 = 100 * USD_ATOMS_PER_DOLLAR;

pub const INITIAL_HOLD: u128 = 50 * USD_ATOMS_PER_DOLLAR + 50 * USD_ATOMS_PER_CENT;

pub const PARTIAL_HOLD: u128 = 30 * USD_ATOMS_PER_DOLLAR + 50 * USD_ATOMS_PER_CENT;

pub const REMAINING_CASH: u128 = 80 * USD_ATOMS_PER_DOLLAR;

pub struct TestDirectory(PathBuf);

impl TestDirectory {
    pub fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let path = std::env::temp_dir().join(format!(
            "riskrt-planck-tcp-{}-{nanos}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&path).unwrap();

        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn scope() -> ExecutionScope {
    ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "risk-gated-tcp-001",
        "paper-account-tcp",
        "paper-portfolio-tcp",
    )
    .unwrap()
}

pub fn client_id() -> NonZeroU16 {
    NonZeroU16::new(7).unwrap()
}

pub fn units() -> Units {
    Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    }
}

/// The controlled peer emits Unix milliseconds.
///
/// This mapping makes no assumption about timestamps
/// emitted by an actual Planck matching-engine process.
pub fn clock() -> ReportClock {
    ReportClock {
        venue_origin: 1_000,
        unix_origin_seconds: 1,
        ticks_per_second: 1_000,
    }
}

pub fn risk_order() -> RiskOrderRef {
    RiskOrderRef {
        approval_id: APPROVAL_ID.to_owned(),
        wire_client_id: WIRE_ID,
        clock: clock(),
    }
}

pub fn instrument() -> InstrumentSpec {
    InstrumentSpec::new(
        InstrumentId::new("PAPER:BTC:USD").unwrap(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::MIN, 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::MIN, 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap()
}

pub fn genesis() -> PaperGenesis {
    let scope = risk_scope(&scope()).unwrap();

    PaperGenesis {
        ledger: LedgerGenesis {
            scope: scope.clone(),

            cash_usd_atoms: INITIAL_CASH,

            products: BTreeMap::from([(Asset::Btc, units())]),

            balances: BTreeMap::from([(Asset::Btc, 0)]),

            history_capacity: 32,
        },

        policy: Policy {
            enabled: true,

            version: 1,

            portfolio_id: scope.portfolio_id,

            max_age_seconds: 60,

            max_price_deviation_bps: 100,

            fee_buffer_bps: 100,

            max_gross_position_cents: 10_000,

            products: BTreeMap::from([(
                Asset::Btc,
                ProductLimits {
                    units: units(),

                    max_order_lots: u64::from(LOTS),

                    max_order_cents: 5_000,

                    max_position_cents: 10_000,
                },
            )]),
        },
    }
}

pub fn market(now: u64) -> MarketEvidence {
    MarketEvidence {
        venue: risk_scope(&scope()).unwrap().venue,

        sequence: 1,

        complete: true,

        marks: BTreeMap::from([(
            Asset::Btc,
            MarketMark {
                units: units(),

                ticks: u64::try_from(PRICE_TICKS).unwrap(),

                observed_at: now,
            },
        )]),
    }
}

pub struct TcpFixture {
    pub ids: ClientIds,

    pub registry: OrderRegistry,

    pub reports: ReportJournal,

    pub claims: PaperClaims,

    pub cancels: CancelClaims,

    pub paper: PaperCoordinator,
}

impl TcpFixture {
    pub fn create(path: &Path) -> Self {
        let mut ids = ClientIds::create(&path.join("ids.journal"), scope(), client_id()).unwrap();

        let checkpoint = ReportCursor::from_login(
            &ids,
            None,
            planck_wire::LoginAccepted {
                session_id: client_id().get(),
                epoch: 100,
                next_report: 1,
                live_from: 1,
                last_client_order_id: 0,
                idle_timeout_ms: 0,
                venue: VENUE,
            },
        )
        .unwrap()
        .checkpoint()
        .clone();

        let reports =
            ReportJournal::create(&path.join("reports.journal"), &ids, &checkpoint).unwrap();

        let mut registry =
            OrderRegistry::create(&path.join("orders.journal"), &ids, &reports).unwrap();

        let claims =
            PaperClaims::create(&path.join("claims.journal"), &registry, &reports).unwrap();

        let cancels =
            CancelClaims::create(&path.join("cancels.journal"), &claims, &registry, &reports)
                .unwrap();

        let spec = instrument();

        let adapter = PlanckAdapter::new(
            scope(),
            vec![SymbolBinding::new(3, spec.clone(), NonZeroU64::MIN)],
        )
        .unwrap();

        let internal_id = ClientOrderId::new("tcp-btc-order-001").unwrap();

        let key = ScopedClientOrderId::new(scope(), internal_id.clone());

        let wire_id = ids.allocate(&key).unwrap();

        assert_eq!(wire_id.get(), WIRE_ID);

        let order = NewOrder::new(
            internal_id,
            spec.id().clone(),
            Side::Buy,
            Quantity::new(u64::from(LOTS)).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(u64::try_from(PRICE_TICKS).unwrap()).unwrap(),
            },
            TimeInForce::Day,
        );

        let request = VenueOrder::new(
            scope(),
            order,
            spec,
            NonZeroU64::MIN,
            VenueProduct::PlanckSymbol(3),
            VenueClientOrderId::Planck(wire_id),
            false,
        )
        .unwrap();

        let registered = registry
            .register(&ids, &reports, &adapter, &request)
            .unwrap();

        assert_eq!(registered, WIRE_ID);

        let paper = PaperCoordinator::create(path.join("riskrt.paper"), genesis()).unwrap();

        Self {
            ids,
            registry,
            reports,
            claims,
            cancels,
            paper,
        }
    }

    pub fn recover(path: &Path) -> Self {
        let ids = ClientIds::recover(&path.join("ids.journal"), scope(), client_id()).unwrap();

        let reports = ReportJournal::recover(&path.join("reports.journal"), &ids).unwrap();

        let registry =
            OrderRegistry::recover(&path.join("orders.journal"), &ids, &reports).unwrap();

        let claims =
            PaperClaims::recover(&path.join("claims.journal"), &registry, &reports).unwrap();

        let cancels =
            CancelClaims::recover(&path.join("cancels.journal"), &claims, &registry, &reports)
                .unwrap();

        let paper =
            PaperCoordinator::recover(path.join("riskrt.paper"), &risk_scope(&scope()).unwrap())
                .unwrap();

        Self {
            ids,
            registry,
            reports,
            claims,
            cancels,
            paper,
        }
    }

    pub fn admit(&mut self) -> PaperAdmission {
        let now = unix_millis().unwrap() / 1_000;

        let correlation = OrderCorrelation {
            approval_id: APPROVAL_ID.to_owned(),

            proposal_id: "tcp-proposal-001".to_owned(),

            leg_id: "spot-leg".to_owned(),

            requested_expires_at: now + 60,

            max_fee_usd_atoms: 50 * USD_ATOMS_PER_CENT,

            clock: clock(),
        };

        admit_registered(
            &mut self.paper,
            &self.registry,
            &self.reports,
            WIRE_ID,
            correlation,
            market(now),
            now,
        )
        .unwrap()
    }
}

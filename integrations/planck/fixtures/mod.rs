//! Controlled BTC-USD paper integration fixtures.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::error::Error;
use std::num::{NonZeroU16, NonZeroU64};

use std::path::Path;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    ClientIds, OrderRegistry, PlanckAdapter, ReportCheckpoint, ReportJournal, SymbolBinding,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

use planck_wire::{
    CancelReason, Canceled, Executed, Liquidity, OrderAccepted, OrderRejected, RejectCode,
    VenueMessage,
};

use riskrt_crypto::{Asset, Policy, ProductLimits, Units};

use riskrt_crypto::ledger::{USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR};

use riskrt_crypto::ledger::durable::LedgerGenesis;

use riskrt_crypto::ledger::durable::paper::{MarketEvidence, MarketMark, PaperGenesis};

use riskrt_planck::{OrderCorrelation, ReportClock, risk_scope};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub const LOTS: u64 = 100_000;

pub const FILL_LOTS: u32 = 40_000;

pub const PRICE_TICKS: u64 = 5_000_000;

const VENUE_ORDER_ID: u64 = 55;

pub fn scope() -> ExecutionScope {
    ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "crypto-integration-001",
        "paper-account-001",
        "paper-portfolio-001",
    )
    .unwrap()
}

pub fn client_id() -> NonZeroU16 {
    NonZeroU16::new(7).unwrap()
}

pub fn epoch() -> NonZeroU64 {
    NonZeroU64::new(100).unwrap()
}

pub fn units() -> Units {
    Units {
        quantity_atoms: 1,

        quantity_scale: 8,

        price_atoms: 1,

        price_scale: 2,
    }
}

pub fn clock() -> ReportClock {
    ReportClock {
        venue_origin: 0,

        unix_origin_seconds: 1_000,

        ticks_per_second: 1_000,
    }
}

pub fn correlation() -> OrderCorrelation {
    OrderCorrelation {
        approval_id: "approval-1".to_owned(),

        proposal_id: "dirac-proposal-1".to_owned(),

        leg_id: "spot-leg".to_owned(),

        requested_expires_at: 1_050,

        max_fee_usd_atoms: 50 * USD_ATOMS_PER_CENT,

        clock: clock(),
    }
}

pub fn genesis() -> PaperGenesis {
    let scope = risk_scope(&scope()).unwrap();

    PaperGenesis {
        ledger: LedgerGenesis {
            scope: scope.clone(),

            cash_usd_atoms: 100 * USD_ATOMS_PER_DOLLAR,

            products: BTreeMap::from([(Asset::Btc, units())]),

            balances: BTreeMap::from([(Asset::Btc, 0)]),

            history_capacity: 64,
        },

        policy: Policy {
            enabled: true,

            version: 1,

            portfolio_id: scope.portfolio_id,

            max_age_seconds: 10,

            max_price_deviation_bps: 100,

            fee_buffer_bps: 100,

            max_gross_position_cents: 10_000,

            products: BTreeMap::from([(
                Asset::Btc,
                ProductLimits {
                    units: units(),

                    max_order_lots: LOTS,

                    max_order_cents: 5_000,

                    max_position_cents: 10_000,
                },
            )]),
        },
    }
}

pub fn market() -> MarketEvidence {
    MarketEvidence {
        venue: risk_scope(&scope()).unwrap().venue,

        sequence: 1,

        complete: true,

        marks: BTreeMap::from([(
            Asset::Btc,
            MarketMark {
                units: units(),

                ticks: PRICE_TICKS,

                observed_at: 1_000,
            },
        )]),
    }
}

pub struct Fixture {
    // Keep the identifier journal exclusively owned
    // for the lifetime of the other recovered stores.
    _ids: ClientIds,

    pub reports: ReportJournal,

    pub registry: OrderRegistry,

    pub wire_client_id: u64,
}

impl Fixture {
    pub fn create(directory: &Path) -> Result<Self> {
        Self::create_with_symbol(directory, "BTC-USD")
    }

    pub fn create_with_symbol(directory: &Path, symbol: &str) -> Result<Self> {
        let scope = scope();

        let mut ids =
            ClientIds::create(&directory.join("ids.journal"), scope.clone(), client_id())?;

        let checkpoint =
            ReportCheckpoint::new(scope.clone(), client_id(), epoch(), NonZeroU64::MIN)?;

        let reports = ReportJournal::create(&directory.join("reports.journal"), &ids, &checkpoint)?;

        let mut registry =
            OrderRegistry::create(&directory.join("orders.journal"), &ids, &reports)?;

        let spec = InstrumentSpec::new(
            InstrumentId::new("PAPER:BTC:USD")?,
            symbol,
            DecimalIncrement::new(NonZeroU64::MIN, 8)?,
            DecimalIncrement::new(NonZeroU64::MIN, 2)?,
            Quantity::new(1)?,
        )?;

        let adapter = PlanckAdapter::new(
            scope.clone(),
            vec![SymbolBinding::new(3, spec.clone(), NonZeroU64::MIN)],
        )?;

        let client_order_id = ClientOrderId::new("order-1")?;

        let key = ScopedClientOrderId::new(scope.clone(), client_order_id.clone());

        let wire_id = ids.allocate(&key)?;

        let order = NewOrder::new(
            client_order_id,
            spec.id().clone(),
            Side::Buy,
            Quantity::new(LOTS)?,
            OrderKind::Limit {
                price: PriceTicks::new(PRICE_TICKS)?,
            },
            TimeInForce::Day,
        );

        let request = VenueOrder::new(
            scope,
            order,
            spec,
            NonZeroU64::MIN,
            VenueProduct::PlanckSymbol(3),
            VenueClientOrderId::Planck(wire_id),
            false,
        )?;

        let wire_client_id = registry.register(&ids, &reports, &adapter, &request)?;

        Ok(Self {
            _ids: ids,

            reports,

            registry,

            wire_client_id,
        })
    }

    pub fn recover(directory: &Path) -> Result<Self> {
        let ids = ClientIds::recover(&directory.join("ids.journal"), scope(), client_id())?;

        let reports = ReportJournal::recover(&directory.join("reports.journal"), &ids)?;

        let registry = OrderRegistry::recover(&directory.join("orders.journal"), &ids, &reports)?;

        let key = ScopedClientOrderId::new(scope(), ClientOrderId::new("order-1")?);

        let wire_client_id = ids
            .lookup(&key)?
            .ok_or("missing recovered client ID")?
            .get();

        Ok(Self {
            _ids: ids,

            reports,

            registry,

            wire_client_id,
        })
    }

    pub fn record(&mut self, message: VenueMessage) -> Result<()> {
        let current = self.reports.checkpoint().clone();

        let sequence = current
            .next_report()
            .get()
            .checked_add(1)
            .and_then(NonZeroU64::new)
            .ok_or("report sequence overflow")?;

        let next = ReportCheckpoint::new(
            current.scope().clone(),
            current.client_id(),
            current.epoch(),
            sequence,
        )?;

        self.reports.append(&current, &message, &next)?;

        Ok(())
    }

    pub fn accept(&mut self) -> Result<()> {
        self.record(VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: self.wire_client_id,

            order_id: VENUE_ORDER_ID,

            timestamp: 1_000,
        }))
    }

    pub fn partial(&mut self) -> Result<()> {
        self.record(VenueMessage::Executed(Executed {
            liquidity: Liquidity::Maker,

            order_id: VENUE_ORDER_ID,

            match_id: 1,

            price: PRICE_TICKS as i32,

            qty: FILL_LOTS,

            leaves: LOTS as u32 - FILL_LOTS,

            timestamp: 2_000,
        }))
    }

    pub fn cancel(&mut self) -> Result<()> {
        self.record(VenueMessage::Canceled(Canceled {
            reason: CancelReason::UserRequested,

            order_id: VENUE_ORDER_ID,

            qty: LOTS as u32 - FILL_LOTS,

            timestamp: 3_000,
        }))
    }

    pub fn reject(&mut self) -> Result<()> {
        self.record(VenueMessage::OrderRejected(OrderRejected {
            client_order_id: self.wire_client_id,

            reason: RejectCode::PriceOutOfBand,
        }))
    }

    /// Construct an older report prefix to exercise
    /// evidence regression detection.
    pub fn empty_reports(&self, path: &Path) -> Result<ReportJournal> {
        let checkpoint = ReportCheckpoint::new(scope(), client_id(), epoch(), NonZeroU64::MIN)?;

        Ok(ReportJournal::create(path, &self._ids, &checkpoint)?)
    }
}

//! Fixed fictional economic contract for the actual
//! Planck paper matching laboratory.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::Path;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};

use pauli_core::{InstrumentId, Quantity, Side};

use riskrt_crypto::{Asset, Policy, ProductLimits, Units};

use riskrt_crypto::ledger::{USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR};

use riskrt_crypto::ledger::durable::LedgerGenesis;

use riskrt_crypto::ledger::durable::paper::{MarketEvidence, MarketMark, PaperGenesis};

use riskrt_planck::{OrderCorrelation, ReportClock, risk_scope};

use riskrt_planck::gate::RiskOrderRef;

use super::input::invalid;

pub type LabResult<T> = Result<T, Box<dyn std::error::Error>>;

pub const WIRE_ID: u64 = 1;

pub const SYMBOL_ID: u16 = 1;

pub const PRICE_TICKS: i32 = 5_000_000;

pub const MAKER_LOTS: u32 = 100_000;

pub const TAKER_LOTS: u32 = 40_000;

pub const CANCEL_LOTS: u32 = MAKER_LOTS - TAKER_LOTS;

pub const INITIAL_CASH: u128 = 100 * USD_ATOMS_PER_DOLLAR;

pub const TRADE_QUOTE: u128 = 20 * USD_ATOMS_PER_DOLLAR;

pub const MAKER_FEE: u128 = 50 * USD_ATOMS_PER_CENT;

pub const TAKER_FEE: u128 = 20 * USD_ATOMS_PER_CENT;

pub const MAKER_INITIAL_HOLD: u128 = 50 * USD_ATOMS_PER_DOLLAR + MAKER_FEE;

pub const MAKER_PARTIAL_HOLD: u128 = 30 * USD_ATOMS_PER_DOLLAR + MAKER_FEE;

pub const PLAN_LIFETIME_MS: u64 = 15_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Maker,
    Taker,
}

impl Role {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Maker => "maker",

            Self::Taker => "taker",
        }
    }

    pub fn client_id(self) -> NonZeroU16 {
        NonZeroU16::new(match self {
            Self::Maker => 7,

            Self::Taker => 8,
        })
        .unwrap()
    }

    pub fn client_order_id(self) -> &'static str {
        match self {
            Self::Maker => "risk-lab-maker-order",

            Self::Taker => "risk-lab-taker-order",
        }
    }

    pub fn approval_id(self) -> &'static str {
        match self {
            Self::Maker => "risk-lab-maker-approval",

            Self::Taker => "risk-lab-taker-approval",
        }
    }

    pub fn side(self) -> Side {
        match self {
            Self::Maker => Side::Buy,

            Self::Taker => Side::Sell,
        }
    }

    pub fn lots(self) -> u64 {
        match self {
            Self::Maker => u64::from(MAKER_LOTS),

            Self::Taker => u64::from(TAKER_LOTS),
        }
    }

    pub fn fee_atoms(self) -> u128 {
        match self {
            Self::Maker => MAKER_FEE,

            Self::Taker => TAKER_FEE,
        }
    }

    pub fn initial_inventory(self) -> u128 {
        match self {
            Self::Maker => 0,

            Self::Taker => u128::from(TAKER_LOTS),
        }
    }

    pub fn expected_cash(self) -> u128 {
        match self {
            Self::Maker => INITIAL_CASH - TRADE_QUOTE,

            Self::Taker => INITIAL_CASH + TRADE_QUOTE,
        }
    }

    pub fn expected_inventory(self) -> u128 {
        match self {
            Self::Maker => u128::from(TAKER_LOTS),

            Self::Taker => 0,
        }
    }

    pub fn scope(self, root: &Path) -> LabResult<ExecutionScope> {
        let run_name = root
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("missing run identity"))?;

        let instance = format!("risk-lab-{run_name}",);

        let (account, portfolio) = match self {
            Self::Maker => ("fictional-maker-account", "fictional-maker-portfolio"),

            Self::Taker => ("fictional-taker-account", "fictional-taker-portfolio"),
        };

        Ok(ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::Paper,
            instance,
            account,
            portfolio,
        )?)
    }

    pub fn risk_order(self) -> RiskOrderRef {
        RiskOrderRef {
            approval_id: self.approval_id().to_owned(),

            wire_client_id: WIRE_ID,

            clock: report_clock(),
        }
    }

    pub fn correlation(self, now: u64) -> LabResult<OrderCorrelation> {
        let expiry = now
            .checked_add(60)
            .ok_or_else(|| invalid("approval expiry overflow"))?;

        Ok(OrderCorrelation {
            approval_id: self.approval_id().to_owned(),

            proposal_id: format!("risk-lab-{}-proposal", self.directory(),),

            leg_id: "spot-leg".to_owned(),

            requested_expires_at: expiry,

            max_fee_usd_atoms: self.fee_atoms(),

            clock: report_clock(),
        })
    }
}

pub fn units() -> Units {
    Units {
        quantity_atoms: 1,

        quantity_scale: 8,

        price_atoms: 1,

        price_scale: 2,
    }
}

/// Planck matching-engine timestamps are expressed
/// in Unix nanoseconds in the inspected source.
///
/// Using Unix second one as the anchor gives an exact
/// conversion without assuming a nonzero epoch offset.
pub fn report_clock() -> ReportClock {
    ReportClock {
        venue_origin: 1_000_000_000,

        unix_origin_seconds: 1,

        ticks_per_second: 1_000_000_000,
    }
}

pub fn instrument() -> LabResult<InstrumentSpec> {
    Ok(InstrumentSpec::new(
        InstrumentId::new("PAPER:BTC:USD")?,
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::MIN, 8)?,
        DecimalIncrement::new(NonZeroU64::MIN, 2)?,
        Quantity::new(1)?,
    )?)
}

pub fn genesis(scope: &ExecutionScope, role: Role) -> LabResult<PaperGenesis> {
    let scope = risk_scope(scope)?;

    Ok(PaperGenesis {
        ledger: LedgerGenesis {
            scope: scope.clone(),

            cash_usd_atoms: INITIAL_CASH,

            products: BTreeMap::from([(Asset::Btc, units())]),

            balances: BTreeMap::from([(Asset::Btc, role.initial_inventory())]),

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

                    max_order_lots: role.lots(),

                    max_order_cents: 5_000,

                    max_position_cents: 10_000,
                },
            )]),
        },
    })
}

pub fn market(scope: &ExecutionScope, now: u64) -> LabResult<MarketEvidence> {
    Ok(MarketEvidence {
        venue: risk_scope(scope)?.venue,

        sequence: 1,

        complete: true,

        marks: BTreeMap::from([(
            Asset::Btc,
            MarketMark {
                units: units(),

                ticks: u64::try_from(PRICE_TICKS)?,

                observed_at: now,
            },
        )]),
    })
}

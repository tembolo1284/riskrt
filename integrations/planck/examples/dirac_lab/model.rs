//! Shared Dirac paper integration economics.

use std::collections::BTreeMap;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::Path;

use pauli_core::instrument::{
    DecimalIncrement,
    InstrumentSpec,
};

use pauli_core::venue::{
    ExecutionEnvironment,
    ExecutionScope,
    VenueId,
};

use pauli_core::{
    InstrumentId,
    Quantity,
    Side,
};

use riskrt_crypto::{
    Asset,
    Policy,
    ProductLimits,
    Units,
};

use riskrt_crypto::ledger::{
    USD_ATOMS_PER_CENT,
    USD_ATOMS_PER_DOLLAR,
};

use riskrt_crypto::ledger::durable::LedgerGenesis;

use riskrt_crypto::ledger::durable::paper::{
    MarketEvidence,
    MarketMark,
    PaperGenesis,
};

use riskrt_planck::{
    OrderCorrelation,
    ReportClock,
    risk_scope,
};

use riskrt_planck::dirac::DayProposal;

use riskrt_planck::gate::RiskOrderRef;

use super::fixture::ACCOUNT_ID;

use super::input::invalid;

pub type LabResult<T> =
    Result<T, Box<dyn std::error::Error>>;

pub const WIRE_ID: u64 = 1;

pub const SYMBOL_ID: u16 = 1;

pub const PRICE_TICKS: i32 = 9_000_000;

pub const MAKER_LOTS: u32 = 10_000;

pub const TAKER_LOTS: u32 = 4_000;

pub const CANCEL_LOTS: u32 =
    MAKER_LOTS - TAKER_LOTS;

pub const INITIAL_CASH: u128 =
    10 * USD_ATOMS_PER_DOLLAR;

pub const TRADE_QUOTE: u128 =
    360 * USD_ATOMS_PER_CENT;

pub const MAKER_FEE: u128 =
    9 * USD_ATOMS_PER_CENT;

pub const TAKER_FEE: u128 =
    4 * USD_ATOMS_PER_CENT;

pub const MAKER_INITIAL_HOLD: u128 =
    909 * USD_ATOMS_PER_CENT;

pub const MAKER_PARTIAL_HOLD: u128 =
    549 * USD_ATOMS_PER_CENT;

#[derive(Debug, Clone, Copy)]
pub enum Role<'a> {
    Maker(&'a DayProposal),

    Taker,
}

impl<'a> Role<'a> {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Maker(_) => "maker",

            Self::Taker => "taker",
        }
    }

    pub fn client_id(self) -> NonZeroU16 {
        NonZeroU16::new(
            match self {
                Self::Maker(_) => 7,

                Self::Taker => 8,
            },
        )
        .unwrap()
    }

    pub fn client_order_id(self) -> &'a str {
        match self {
            Self::Maker(proposal) => {
                proposal.client_order_id()
            }

            Self::Taker => {
                "shared-paper-seller"
            }
        }
    }

    pub fn approval_id(self) -> String {
        match self {
            Self::Maker(proposal) => {
                proposal.approval_id()
            }

            Self::Taker => {
                "shared-paper-seller-approval"
                    .to_owned()
            }
        }
    }

    pub fn side(self) -> Side {
        match self {
            Self::Maker(_) => Side::Buy,

            Self::Taker => Side::Sell,
        }
    }

    pub fn lots(self) -> u64 {
        match self {
            Self::Maker(proposal) => {
                proposal.lots()
            }

            Self::Taker => {
                u64::from(TAKER_LOTS)
            }
        }
    }

    pub fn scope(
        self,
        root: &Path,
    ) -> LabResult<ExecutionScope> {
        let run_name = root
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                invalid("missing run identity")
            })?;

        let instance =
            format!("dirac-lab-{run_name}");

        let (account, portfolio) =
            match self {
                Self::Maker(_) => (
                    ACCOUNT_ID,
                    "paper-portfolio-001",
                ),

                Self::Taker => (
                    "shared-seller-account",
                    "shared-seller-portfolio",
                ),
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
            approval_id: self.approval_id(),

            wire_client_id: WIRE_ID,

            clock: report_clock(),
        }
    }

    /// Only the independently funded synthetic
    /// seller uses the generic laboratory admission.
    ///
    /// The maker must use review_registered_day.
    pub fn correlation(
        self,
        now: u64,
    ) -> LabResult<OrderCorrelation> {
        if matches!(self, Self::Maker(_)) {
            return Err(
                invalid(
                    "maker requires explicit Dirac review",
                )
                .into(),
            );
        }

        let expires_at = now
            .checked_add(60)
            .ok_or_else(|| {
                invalid("expiry overflow")
            })?;

        Ok(OrderCorrelation {
            approval_id: self.approval_id(),

            proposal_id:
                "shared-paper-seller-proposal"
                    .to_owned(),

            leg_id:
                "spot-leg".to_owned(),

            requested_expires_at: expires_at,

            max_fee_usd_atoms: TAKER_FEE,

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

pub fn report_clock() -> ReportClock {
    ReportClock {
        venue_origin:
            1_000_000_000,

        unix_origin_seconds: 1,

        ticks_per_second:
            1_000_000_000,
    }
}

pub fn instrument() -> LabResult<InstrumentSpec> {
    Ok(InstrumentSpec::new(
        InstrumentId::new(
            "CRYPTO:SPOT:BTC:USD",
        )?,

        "BTC-USD",

        DecimalIncrement::new(
            NonZeroU64::MIN,
            8,
        )?,

        DecimalIncrement::new(
            NonZeroU64::MIN,
            2,
        )?,

        Quantity::new(1)?,
    )?)
}

pub fn genesis(
    scope: &ExecutionScope,
    role: Role<'_>,
) -> LabResult<PaperGenesis> {
    let scope = risk_scope(scope)?;

    let initial_btc = match role {
        Role::Maker(_) => 0,

        Role::Taker => {
            u128::from(TAKER_LOTS)
        }
    };

    Ok(PaperGenesis {
        ledger: LedgerGenesis {
            scope: scope.clone(),

            cash_usd_atoms: INITIAL_CASH,

            products: BTreeMap::from([
                (Asset::Btc, units()),
            ]),

            balances: BTreeMap::from([
                (Asset::Btc, initial_btc),
            ]),

            history_capacity: 32,
        },

        policy: Policy {
            enabled: true,

            version: 1,

            portfolio_id:
                scope.portfolio_id,

            max_age_seconds: 60,

            max_price_deviation_bps: 100,

            fee_buffer_bps: 100,

            max_gross_position_cents: 2_000,

            products: BTreeMap::from([
                (
                    Asset::Btc,
                    ProductLimits {
                        units: units(),

                        max_order_lots:
                            u64::from(MAKER_LOTS),

                        max_order_cents: 900,

                        max_position_cents: 2_000,
                    },
                ),
            ]),
        },
    })
}

/// Independently supplied laboratory risk mark.
///
/// Its sequence is independent of Dirac's proposal
/// sequence. This does not authenticate live market data.
pub fn independent_market(
    scope: &ExecutionScope,
    sequence: u64,
    now: u64,
) -> LabResult<MarketEvidence> {
    Ok(MarketEvidence {
        venue: risk_scope(scope)?.venue,

        sequence,

        complete: true,

        marks: BTreeMap::from([
            (
                Asset::Btc,
                MarketMark {
                    units: units(),

                    ticks:
                        u64::try_from(PRICE_TICKS)?,

                    observed_at: now,
                },
            ),
        ]),
    })
}

/// Compatibility with the existing seller store.
pub fn market(
    scope: &ExecutionScope,
    now: u64,
) -> LabResult<MarketEvidence> {
    independent_market(
        scope,
        1,
        now,
    )
}

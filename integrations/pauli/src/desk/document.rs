//! The exposure file riskrt writes for the desk,
//! schema `riskrt.desk-exposure.v1`.
//!
//! Money is decimal text with exactly two decimals. Ratios are
//! whole basis points, rounded up. Quantities and prices are the
//! exact values Pauli recorded, written without trailing zeros.
//!
//! `units` gives the decimals of a lot and of a price tick. A
//! line whose product is measured in a finer tick says so with
//! its own `price_scale`. Every other line leaves it out.
//!
//! A file is accepted only when every number in it can be
//! derived again from the quantities, marks and limits it
//! records.

use serde::{Deserialize, Serialize};

use super::decimal::{Decimal, cents};

use riskrt_crypto::Asset;

use super::exposure::{self, UNITS};

use super::{DeskError, Environment, Refusal, envelope, is_currency, is_hash, is_label, shown};

pub const SCHEMA: &str = "riskrt.desk-exposure.v1";

pub(crate) const BASIS: &str = "pauli-desk-observation";
pub(crate) const QUOTE: &str = "USD";
pub(crate) const VALUATION: &str = "ask";
pub(crate) const VALUE_AT: &str = "bid";

const MAX_OUTSIDE: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exposure {
    /// `live` or `fixture`. A fixture is fictional.
    pub environment: String,

    pub venue: String,

    /// Always `pauli-desk-observation`: venue-observed wallet
    /// balances, not a reconciled riskrt ledger.
    pub basis: String,

    pub quote_currency: String,

    /// Always `ask`: long inventory is valued at the offer.
    pub valuation: String,

    pub assessed_at_ms: u64,

    /// The oldest evidence any measured line rests on.
    pub evidence_as_of_ms: u64,

    pub max_age_seconds: u64,

    pub policy: PolicyRef,

    pub inputs: Inputs,

    pub units: UnitsRef,

    /// One line per product the policy covers, in riskrt's
    /// asset order.
    pub assets: Vec<AssetLine>,

    pub gross: GrossLine,

    /// What the holdings and the cash are worth. Present only
    /// when the summary was asked to state it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portfolio: Option<PortfolioLine>,

    /// Wallets that are not part of any number above.
    pub outside: Vec<Outside>,

    /// Always false. The summary never claims a complete,
    /// reconciled or idle portfolio.
    pub complete_and_idle: bool,

    pub accounting_posted: bool,

    pub trading_authorized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyRef {
    pub version: u64,

    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    pub balances: InputRef,

    pub marks: InputRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputRef {
    /// The checksum Pauli sealed the file with.
    pub body_sha256: String,

    pub observed_start_ms: u64,

    pub observed_end_ms: u64,
}

/// Decimal places of one lot and of one price tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitsRef {
    pub quantity_scale: u32,

    pub price_scale: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase", deny_unknown_fields)]
pub enum AssetLine {
    Measured {
        product: String,

        /// Wallet total and available amount, summed over the
        /// product's wallets.
        total: String,

        available: String,

        /// The total rounded up to lots.
        position_lots: u64,

        bid: String,

        ask: String,

        /// The ask rounded up to ticks.
        mark_ticks: u64,

        /// Decimals of this line's tick, when the product is
        /// measured in a finer tick than `units.price_scale`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        price_scale: Option<u8>,

        /// The older of the balances and this product's mark.
        as_of_ms: u64,

        marked_usd: String,

        limit_usd: String,

        utilization_bps: u64,

        headroom_usd: String,

        excess_usd: String,

        breached: bool,

        /// Share of the measured gross. Absent when the gross
        /// is unknown.
        concentration_bps: Option<u64>,
    },

    Unknown {
        product: String,

        limit_usd: String,

        reason: String,
    },
}

impl AssetLine {
    pub fn product(&self) -> &str {
        match self {
            Self::Measured { product, .. } | Self::Unknown { product, .. } => product,
        }
    }

    pub const fn is_measured(&self) -> bool {
        matches!(self, Self::Measured { .. })
    }

    pub const fn is_breached(&self) -> bool {
        matches!(self, Self::Measured { breached: true, .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase", deny_unknown_fields)]
pub enum GrossLine {
    Measured {
        marked_usd: String,

        limit_usd: String,

        utilization_bps: u64,

        headroom_usd: String,

        excess_usd: String,

        breached: bool,
    },

    /// At least one covered product could not be measured,
    /// so no total is stated.
    Unknown { limit_usd: String, reason: String },
}

impl GrossLine {
    pub const fn is_measured(&self) -> bool {
        matches!(self, Self::Measured { .. })
    }

    pub const fn is_breached(&self) -> bool {
        matches!(self, Self::Measured { breached: true, .. })
    }
}

/// What the measured holdings and the cash are worth.
///
/// A value, not an exposure: holdings are priced at the bid
/// and every amount rounds down to cents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase", deny_unknown_fields)]
pub enum PortfolioLine {
    Measured {
        /// Always `bid`: what long inventory would fetch.
        valuation: String,

        /// The cash wallets' total, exactly as the venue states it.
        cash: String,

        cash_usd: String,

        /// One value per covered product, in the order of `assets`.
        holdings: Vec<Valued>,

        holdings_usd: String,

        /// Wallets the limits file counts as cash at one dollar
        /// a unit, in currency order. Absent when it names none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        par_cash: Vec<ParCash>,

        /// Their sum. Present exactly when `par_cash` is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        par_cash_usd: Option<String>,

        /// The holdings plus the cash and the cash at par.
        net_usd: String,

        /// The wallets listed in `outside` that are not
        /// counted at par. No amount here includes them.
        unvalued_wallets: u64,
    },

    /// A covered product or the cash could not be measured,
    /// so no value is stated.
    Unknown { reason: String },
}

impl PortfolioLine {
    pub const fn is_measured(&self) -> bool {
        matches!(self, Self::Measured { .. })
    }
}

/// A wallet counted as cash at one dollar a unit because the
/// limits file says so. No mark supports that price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParCash {
    pub currency: String,

    /// The wallets' total, exactly as the venue states it.
    pub total: String,

    pub value_usd: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Valued {
    pub product: String,

    pub value_usd: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outside {
    pub currency: String,

    pub reason: String,
}

impl Exposure {
    /// The sealed file, as indented JSON.
    pub fn to_json(&self) -> Result<String, DeskError> {
        let body = serde_json::to_value(self)
            .map_err(|error| DeskError::new(Refusal::Document, error.to_string()))?;

        envelope::seal(SCHEMA, body).map_err(|reason| DeskError::new(Refusal::Document, reason))
    }

    /// Open a sealed file and check every number in it.
    pub fn open(bytes: &[u8]) -> Result<Self, DeskError> {
        let refuse = |reason: String| DeskError::new(Refusal::Document, reason);

        let opened = envelope::open(bytes, SCHEMA).map_err(refuse)?;

        let exposure: Self = serde_json::from_value(opened.body).map_err(|error| {
            refuse(format!(
                "unexpected layout: {}",
                shown(&error.to_string(), 120)
            ))
        })?;

        exposure.check().map_err(refuse)?;

        Ok(exposure)
    }

    pub fn has_breach(&self) -> bool {
        self.gross.is_breached() || self.assets.iter().any(AssetLine::is_breached)
    }

    /// One line without any amount.
    pub fn counts(&self) -> String {
        let measured = self.assets.iter().filter(|line| line.is_measured()).count();

        let value = match &self.portfolio {
            Some(line) if line.is_measured() => ", value measured",

            Some(_) => ", value unknown",

            None => "",
        };

        format!(
            "{measured} measured, {} unknown, gross {}, {}, {} outside{value}",
            self.assets.len() - measured,
            if self.gross.is_measured() {
                "measured"
            } else {
                "unknown"
            },
            if self.has_breach() {
                "LIMIT BREACHED"
            } else {
                "no breach"
            },
            self.outside.len()
        )
    }

    /// Every line, for a terminal.
    pub fn report(&self) -> String {
        let mut out = format!(
            "{} {} exposure, valued at the {}, policy version {}\n",
            self.environment, self.venue, self.valuation, self.policy.version
        );

        for line in &self.assets {
            match line {
                AssetLine::Measured {
                    product,
                    total,
                    ask,
                    marked_usd,
                    limit_usd,
                    utilization_bps,
                    breached,
                    concentration_bps,
                    ..
                } => {
                    let share = concentration_bps
                        .map_or_else(|| "share unknown".to_owned(), |bps| percent(bps) + " share");

                    out.push_str(&format!(
                        "  {product}  {total} at {ask} = {marked_usd} USD, \
                         {} of limit {limit_usd}, {share}{}\n",
                        percent(*utilization_bps),
                        if *breached { ", BREACHED" } else { "" }
                    ));
                }

                AssetLine::Unknown {
                    product,
                    limit_usd,
                    reason,
                } => out.push_str(&format!(
                    "  {product}  UNKNOWN: {reason}. Limit {limit_usd}\n"
                )),
            }
        }

        match &self.gross {
            GrossLine::Measured {
                marked_usd,
                limit_usd,
                utilization_bps,
                breached,
                ..
            } => out.push_str(&format!(
                "  gross    {marked_usd} USD, {} of limit {limit_usd}{}\n",
                percent(*utilization_bps),
                if *breached { ", BREACHED" } else { "" }
            )),

            GrossLine::Unknown { limit_usd, reason } => {
                out.push_str(&format!(
                    "  gross    UNKNOWN: {reason}. Limit {limit_usd}\n"
                ));
            }
        }

        match &self.portfolio {
            Some(PortfolioLine::Measured {
                valuation,
                cash_usd,
                holdings_usd,
                par_cash_usd,
                net_usd,
                unvalued_wallets,
                ..
            }) => {
                let par = match par_cash_usd {
                    Some(total) => format!(", cash at par {total}"),

                    None => String::new(),
                };

                out.push_str(&format!(
                    "  value    {net_usd} USD at the {valuation}: holdings {holdings_usd}, \
                     cash {cash_usd}{par}, {unvalued_wallets} wallets not valued\n"
                ));
            }

            Some(PortfolioLine::Unknown { reason }) => {
                out.push_str(&format!("  value    UNKNOWN: {reason}\n"));
            }

            None => {}
        }

        for entry in &self.outside {
            out.push_str(&format!(
                "  outside  {}: {}\n",
                entry.currency, entry.reason
            ));
        }

        out.push_str("  Diagnostic only. Not a complete or reconciled portfolio.\n");

        out
    }

    fn check(&self) -> Result<(), String> {
        if Environment::parse(&self.environment).is_none() || !is_label(&self.venue) {
            return Err("invalid environment or venue".to_owned());
        }

        if self.basis != BASIS || self.quote_currency != QUOTE || self.valuation != VALUATION {
            return Err("unknown basis, quote currency or valuation".to_owned());
        }

        if self.complete_and_idle || self.accounting_posted || self.trading_authorized {
            return Err("file claims authority a summary never has".to_owned());
        }

        if self.units.quantity_scale != UNITS.quantity_scale
            || self.units.price_scale != UNITS.price_scale
        {
            return Err("unknown units".to_owned());
        }

        if self.policy.version == 0
            || !is_hash(&self.policy.sha256)
            || !is_hash(&self.inputs.balances.body_sha256)
            || !is_hash(&self.inputs.marks.body_sha256)
            || self.max_age_seconds == 0
        {
            return Err("invalid policy or input reference".to_owned());
        }

        for input in [&self.inputs.balances, &self.inputs.marks] {
            if input.observed_start_ms == 0 || input.observed_end_ms < input.observed_start_ms {
                return Err("invalid input clock".to_owned());
            }
        }

        if self.evidence_as_of_ms == 0 || self.evidence_as_of_ms > self.assessed_at_ms {
            return Err("invalid assessment clock".to_owned());
        }

        self.check_lines()?;

        self.check_outside()?;

        self.check_portfolio()
    }

    /// Derive the value again from the recorded lines and cash
    /// and require the same result.
    fn check_portfolio(&self) -> Result<(), String> {
        let Some(recorded) = &self.portfolio else {
            return Ok(());
        };

        let funds = match recorded {
            PortfolioLine::Measured {
                valuation,
                cash,
                par_cash,
                ..
            } => {
                if valuation != VALUE_AT {
                    return Err("unknown portfolio valuation".to_owned());
                }

                let cash = Decimal::parse(cash)
                    .filter(|value| value.text() == *cash)
                    .ok_or("invalid cash amount")?;

                let mut par = Vec::with_capacity(par_cash.len());

                for entry in par_cash {
                    let total = Decimal::parse(&entry.total)
                        .filter(|value| value.text() == entry.total)
                        .ok_or("invalid cash at par amount")?;

                    // One entry a currency, in currency order.
                    let ordered = par
                        .last()
                        .is_none_or(|(last, _): &(String, Decimal)| *last < entry.currency);

                    if !is_currency(&entry.currency) || entry.currency == QUOTE || !ordered {
                        return Err("invalid cash at par wallet".to_owned());
                    }

                    par.push((entry.currency.clone(), total));
                }

                Ok((cash, par))
            }

            PortfolioLine::Unknown { reason } => {
                if reason.is_empty() || shown(reason, 200) != *reason {
                    return Err("invalid portfolio line".to_owned());
                }

                Err(reason.clone())
            }
        };

        let derived =
            exposure::value(&self.assets, funds, &self.outside).map_err(|error| error.reason)?;

        if derived != *recorded {
            return Err(
                "the value does not follow from the recorded quantities, bids and cash".to_owned(),
            );
        }

        Ok(())
    }

    /// Derive every line again from what it records and
    /// require the same result.
    fn check_lines(&self) -> Result<(), String> {
        if self.assets.is_empty() {
            return Err("no covered product".to_owned());
        }

        let mut derived = Vec::with_capacity(self.assets.len());

        let mut previous = None;

        for line in &self.assets {
            let asset = Asset::ALL
                .into_iter()
                .find(|asset| asset.product() == line.product())
                .ok_or("unknown product")?;

            if previous.is_some_and(|previous| previous >= asset) {
                return Err("products are repeated or out of order".to_owned());
            }

            previous = Some(asset);

            derived.push(match line {
                AssetLine::Measured {
                    total,
                    available,
                    bid,
                    ask,
                    as_of_ms,
                    limit_usd,
                    ..
                } => {
                    if *as_of_ms < self.evidence_as_of_ms || *as_of_ms > self.assessed_at_ms {
                        return Err(format!("invalid {} clock", line.product()));
                    }

                    let decimal = |text: &String| {
                        Decimal::parse(text)
                            .filter(|value| value.text() == *text)
                            .ok_or(format!("invalid {} amount", line.product()))
                    };

                    exposure::measure(
                        asset,
                        decimal(total)?,
                        decimal(available)?,
                        decimal(bid)?,
                        decimal(ask)?,
                        *as_of_ms,
                        cents(limit_usd).ok_or("invalid limit")?,
                    )
                    .map_err(|error| error.reason)?
                }

                AssetLine::Unknown {
                    limit_usd, reason, ..
                } => {
                    if cents(limit_usd).is_none_or(|cents| cents == 0)
                        || reason.is_empty()
                        || shown(reason, 200) != *reason
                    {
                        return Err(format!("invalid {} line", line.product()));
                    }

                    line.clone()
                }
            });
        }

        let limit_usd = match &self.gross {
            GrossLine::Measured { limit_usd, .. } | GrossLine::Unknown { limit_usd, .. } => {
                limit_usd
            }
        };

        let gross = exposure::gross(&mut derived, cents(limit_usd).ok_or("invalid gross limit")?)
            .map_err(|error| error.reason)?;

        if derived != self.assets || gross != self.gross {
            return Err("numbers do not follow from the recorded quantities and marks".to_owned());
        }

        Ok(())
    }

    fn check_outside(&self) -> Result<(), String> {
        if self.outside.len() > MAX_OUTSIDE {
            return Err("too many wallets outside".to_owned());
        }

        let covered: Vec<&str> = self
            .assets
            .iter()
            .filter_map(|line| line.product().strip_suffix("-USD"))
            .collect();

        let mut previous: Option<&str> = None;

        for entry in &self.outside {
            if !is_currency(&entry.currency)
                || entry.reason.is_empty()
                || shown(&entry.reason, 200) != entry.reason
                || covered.contains(&entry.currency.as_str())
                || previous.is_some_and(|previous| previous >= entry.currency.as_str())
            {
                return Err("invalid, repeated or covered wallet outside".to_owned());
            }

            previous = Some(&entry.currency);
        }

        Ok(())
    }
}

/// Basis points as a percentage with two decimals.
pub(crate) fn percent(bps: u64) -> String {
    format!("{}.{:02}%", bps / 100, bps % 100)
}

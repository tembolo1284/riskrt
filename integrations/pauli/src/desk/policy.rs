//! Exposure limits for the desk summary,
//! schema `riskrt.desk-exposure-policy.v1`.
//!
//! The file is written by hand and kept outside the repository.
//! There are no defaults: every covered product needs its own
//! limit, and the gross limit must be stated.
//!
//! ~~~json
//! {
//!   "schema": "riskrt.desk-exposure-policy.v1",
//!   "version": 1,
//!   "max_age_seconds": 120,
//!   "max_gross_position_usd": "5000",
//!   "products": {
//!     "BTC-USD": { "max_position_usd": "2000" }
//!   },
//!   "cash_at_par": ["USDC"]
//! }
//! ~~~
//!
//! `cash_at_par` is optional. It names wallets that the
//! portfolio value counts as cash at one dollar a unit. That
//! price is the file's own statement and no mark supports it.
//! It changes no exposure and no limit.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use serde_json::Value;

use riskrt_crypto::Asset;

use super::decimal::Decimal;

use super::document::QUOTE;

use super::{envelope, is_currency, shown};

pub const POLICY_SCHEMA: &str = "riskrt.desk-exposure-policy.v1";

const MAX_AGE_LIMIT_SECONDS: u64 = 3_600;

const MAX_CASH_AT_PAR: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    version: u64,
    max_age_seconds: u64,
    max_gross_position_usd: String,
    products: BTreeMap<String, Product>,

    #[serde(default)]
    cash_at_par: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Product {
    max_position_usd: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExposurePolicy {
    pub(crate) version: u64,

    pub(crate) max_age_seconds: u64,

    pub(crate) max_gross_cents: u128,

    /// Position limit in USD cents for each covered asset.
    pub(crate) limits: BTreeMap<Asset, u128>,

    /// Wallets the portfolio value counts as cash at one
    /// dollar a unit.
    pub(crate) cash_at_par: BTreeSet<String>,

    /// SHA-256 of the policy as compact JSON with sorted keys.
    pub(crate) sha256: String,
}

pub(crate) fn parse(bytes: &[u8]) -> Result<ExposurePolicy, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("not JSON: {}", shown(&error.to_string(), 120)))?;

    let sha256 = envelope::digest(&value)?;

    let file: File = serde_json::from_value(value)
        .map_err(|error| format!("unexpected layout: {}", shown(&error.to_string(), 120)))?;

    if file.schema != POLICY_SCHEMA {
        return Err(format!(
            "schema is {}, expected {POLICY_SCHEMA}",
            shown(&file.schema, 64)
        ));
    }

    if file.version == 0 {
        return Err("version must be at least 1".to_owned());
    }

    if file.max_age_seconds == 0 || file.max_age_seconds > MAX_AGE_LIMIT_SECONDS {
        return Err(format!(
            "max_age_seconds must be between 1 and {MAX_AGE_LIMIT_SECONDS}"
        ));
    }

    let max_gross_cents = limit(&file.max_gross_position_usd)
        .ok_or("max_gross_position_usd must be a positive amount in dollars and cents")?;

    if file.products.is_empty() {
        return Err("products must name at least one product".to_owned());
    }

    let mut limits = BTreeMap::new();

    for (name, product) in &file.products {
        let asset = Asset::ALL
            .into_iter()
            .find(|asset| asset.product() == name)
            .ok_or_else(|| format!("riskrt does not model {}", shown(name, 32)))?;

        let cents = limit(&product.max_position_usd).ok_or_else(|| {
            format!("{name} max_position_usd must be a positive amount in dollars and cents")
        })?;

        limits.insert(asset, cents);
    }

    if file.cash_at_par.len() > MAX_CASH_AT_PAR {
        return Err(format!(
            "cash_at_par may name at most {MAX_CASH_AT_PAR} currencies"
        ));
    }

    let mut cash_at_par = BTreeSet::new();

    for currency in &file.cash_at_par {
        if !is_currency(currency) {
            return Err(format!(
                "cash_at_par names {}, which is not a currency code",
                shown(currency, 32)
            ));
        }

        if currency == QUOTE {
            return Err(format!(
                "cash_at_par must not name {QUOTE}, which is the cash itself"
            ));
        }

        if Asset::ALL.into_iter().any(|asset| base(asset) == currency) {
            return Err(format!(
                "cash_at_par must not name {currency}, which riskrt prices"
            ));
        }

        if !cash_at_par.insert(currency.clone()) {
            return Err(format!("cash_at_par names {currency} twice"));
        }
    }

    Ok(ExposurePolicy {
        version: file.version,

        max_age_seconds: file.max_age_seconds,

        max_gross_cents,

        limits,

        cash_at_par,

        sha256,
    })
}

/// A positive USD amount with at most two decimals, in cents.
fn limit(text: &str) -> Option<u128> {
    Decimal::parse(text)?.exact_at(2).filter(|cents| *cents > 0)
}

/// The base currency of a modelled product.
pub(crate) fn base(asset: Asset) -> &'static str {
    match asset {
        Asset::Btc => "BTC",
        Asset::Eth => "ETH",
        Asset::Sol => "SOL",
        Asset::Ada => "ADA",
        Asset::Xrp => "XRP",
        Asset::Link => "LINK",
    }
}

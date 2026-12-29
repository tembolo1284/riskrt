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
//!   }
//! }
//! ~~~

use std::collections::BTreeMap;

use serde::Deserialize;

use serde_json::Value;

use riskrt_crypto::Asset;

use super::decimal::Decimal;

use super::{envelope, shown};

pub const POLICY_SCHEMA: &str = "riskrt.desk-exposure-policy.v1";

/// The assets the desk summary covers. riskrt-crypto also models ADA, XRP
/// and LINK. The summary does not value them yet.
pub(crate) const MODELLED: [Asset; 3] = [Asset::Btc, Asset::Eth, Asset::Sol];

const MAX_AGE_LIMIT_SECONDS: u64 = 3_600;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    version: u64,
    max_age_seconds: u64,
    max_gross_position_usd: String,
    products: BTreeMap<String, Product>,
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
        let asset = MODELLED
            .into_iter()
            .find(|asset| asset.product() == name)
            .ok_or_else(|| format!("riskrt does not model {}", shown(name, 32)))?;

        let cents = limit(&product.max_position_usd).ok_or_else(|| {
            format!("{name} max_position_usd must be a positive amount in dollars and cents")
        })?;

        limits.insert(asset, cents);
    }

    Ok(ExposurePolicy {
        version: file.version,

        max_age_seconds: file.max_age_seconds,

        max_gross_cents,

        limits,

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

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result, require};

pub const SCALE: u128 = 1_000_000_000_000_000_000;

pub fn identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s.bytes().all(|b| (33..=126).contains(&b))
}

pub fn checksum(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// The admissible schema contains only ASCII identifiers, booleans,
// integer counts and decimal atom strings.
pub fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut value = serde_json::to_value(value)?;
    value.sort_all_objects();
    Ok(serde_json::to_vec(&value)?)
}

pub fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn identity(parts: &[&str]) -> Result<String> {
    Ok(hash(&canonical(&parts)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    OfflineOnly,
    SupervisedLive,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OfflineOnly => "OfflineOnly",
            Self::SupervisedLive => "SupervisedLive",
        }
    }
}

impl std::str::FromStr for Mode {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "OfflineOnly" => Ok(Self::OfflineOnly),
            "SupervisedLive" => Ok(Self::SupervisedLive),
            _ => Err(Error::Invalid("explicit execution mode required")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scope {
    pub mode: Mode,
    pub venue: String,
    pub portfolio_id: String,
    pub product_id: String,
}

/// Local configured association, not proof of venue account ownership.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Binding {
    account_id: String,
    pub(crate) scope: Scope,
}

impl Binding {
    pub fn new(account_id: &str, mode: Mode, portfolio_id: &str) -> Result<Self> {
        require(identifier(account_id), "invalid local account ID")?;
        require(identifier(portfolio_id), "invalid portfolio ID")?;

        Ok(Self {
            account_id: account_id.into(),
            scope: Scope {
                mode,
                venue: "coinbase-spot".into(),
                portfolio_id: portfolio_id.into(),
                product_id: "BTC-USD".into(),
            },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Atoms(pub u128);

impl TryFrom<String> for Atoms {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        require(
            !text.is_empty()
                && text.len() <= 39
                && text.bytes().all(|b| b.is_ascii_digit())
                && (text == "0" || !text.starts_with('0')),
            "noncanonical atoms",
        )?;

        Ok(Self(
            text.parse().map_err(|_| Error::Invalid("atom overflow"))?,
        ))
    }
}

impl From<Atoms> for String {
    fn from(value: Atoms) -> Self {
        value.0.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub plan_digest: String,
    pub claim_sha256: String,
    pub completion_sha256: String,
    pub evidence_file_sha256: String,
    pub identity_recovered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fill {
    pub execution_id: String,
    pub entry_id: String,
    pub trade_id: String,
    pub trade_time: String,
    pub base_atoms: Atoms,
    pub price_atoms: Atoms,
    pub gross_quote_atoms: Atoms,
    pub commission_reported_atoms: Atoms,
    pub commission_currency: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Order {
    pub export_id: String,
    pub export_body_sha256: String,
    pub client_order_id: String,
    pub venue_order_id: String,
    pub terminal_status: String,
    pub side: String,
    pub base_asset: String,
    pub quote_asset: String,
    pub requested_base_atoms: Atoms,
    pub filled_base_atoms: Atoms,
    pub unfilled_base_atoms: Atoms,
    pub limit_price_atoms: Atoms,
    pub base_increment_atoms: Atoms,
    pub price_increment_atoms: Atoms,
    pub gross_quote_atoms: Atoms,
    pub commission_reported_atoms: Atoms,
    pub source: Source,
    pub executions: Vec<Fill>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Totals {
    pub order_count: usize,
    pub execution_count: usize,
    pub filled_base_atoms: Atoms,
    pub gross_quote_atoms: Atoms,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Body {
    pub scope: Scope,
    pub amount_scale: u8,
    pub orders: Vec<Order>,
    pub totals: Totals,
    pub source_provenance_verified: bool,
    pub account_mapping_verified: bool,
    pub fee_denomination_verified: bool,
    pub wallet_reconciled: bool,
    pub accounting_posted: bool,
    pub reservation_released: bool,
    pub trading_authorized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Envelope {
    pub schema: String,
    pub body_sha256: String,
    pub body: Body,
}

/// These flags are deliberately false for all accepted intake.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Authority {
    source_provenance_verified: bool,
    account_mapping_verified: bool,
    fee_denomination_verified: bool,
    wallet_reconciled: bool,
    accounting_posted: bool,
    reservation_released: bool,
    trading_authorized: bool,
}

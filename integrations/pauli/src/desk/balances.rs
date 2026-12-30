//! Pauli's view-only wallet balances,
//! schema `pauli.desk-observation.v1`.
//!
//! The file is accepted whole or not at all. A row whose total
//! is not exactly its available plus its held amount is damaged.

use serde::Deserialize;

use super::decimal::Decimal;

use super::{Environment, envelope, is_currency, is_hash, is_label, shown};

pub(crate) const SCHEMA: &str = "pauli.desk-observation.v1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    environment: String,
    venue: String,
    key_scope: String,
    portfolio_hash: String,
    observed_start_ms: u64,
    observed_end_ms: u64,
    accounts_observed: u64,
    zero_balance_accounts: u64,
    inactive_accounts: u64,
    unreadable_accounts: Vec<Unreadable>,
    cash_currency: String,
    cash: Vec<Wallet>,
    positions: Vec<Wallet>,
    accounting_posted: bool,
    trading_authorized: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wallet {
    currency: String,
    account_hash: String,
    available: String,
    held: String,
    total: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unreadable {
    currency: String,
    account_hash: String,
    reason: String,

    /// The venue's amounts for a wallet it reports as not ready to
    /// trade. Given together or not at all. riskrt checks them and
    /// uses them for nothing: the wallet stays unreadable.
    #[serde(default)]
    available: Option<String>,
    #[serde(default)]
    held: Option<String>,
    #[serde(default)]
    total: Option<String>,
}

/// One non-cash wallet with a balance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Holding {
    pub(crate) currency: String,

    pub(crate) total: Decimal,

    pub(crate) available: Decimal,
}

/// A validated balances file.
#[derive(Debug)]
pub(crate) struct Balances {
    pub(crate) environment: Environment,

    pub(crate) venue: String,

    pub(crate) body_sha256: String,

    pub(crate) observed_start_ms: u64,

    pub(crate) observed_end_ms: u64,

    pub(crate) holdings: Vec<Holding>,

    pub(crate) cash_currency: String,

    /// The wallets of the cash currency.
    pub(crate) cash: Vec<Holding>,

    /// Currencies of wallets Pauli could not read.
    pub(crate) unreadable: Vec<String>,

    /// The unreadable wallets the venue reports as not ready to
    /// trade, which is Pauli's reason `account is not ready`.
    pub(crate) not_ready: Vec<String>,
}

/// Pauli's reason for a wallet the venue reports as not ready.
const NOT_READY: &str = "account is not ready";

pub(crate) fn parse(bytes: &[u8]) -> Result<Balances, String> {
    let opened = envelope::open(bytes, SCHEMA)?;

    let body: Body = serde_json::from_value(opened.body)
        .map_err(|error| format!("unexpected layout: {}", shown(&error.to_string(), 120)))?;

    let environment =
        Environment::parse(&body.environment).ok_or("unknown environment".to_owned())?;

    if body.key_scope != "view-only" || body.accounting_posted || body.trading_authorized {
        return Err("file claims authority riskrt does not accept".to_owned());
    }

    if !is_label(&body.venue) || !is_hash(&body.portfolio_hash) || !is_currency(&body.cash_currency)
    {
        return Err("invalid venue, portfolio hash or cash currency".to_owned());
    }

    if body.observed_start_ms == 0 || body.observed_end_ms < body.observed_start_ms {
        return Err("invalid clock".to_owned());
    }

    let cash = body
        .cash
        .iter()
        .map(|wallet| row(wallet, &body.cash_currency, true))
        .collect::<Result<Vec<_>, _>>()?;

    let holdings = body
        .positions
        .iter()
        .map(|wallet| row(wallet, &body.cash_currency, false))
        .collect::<Result<Vec<_>, _>>()?;

    let explained = [
        body.cash.len() as u64,
        body.positions.len() as u64,
        body.unreadable_accounts.len() as u64,
        body.zero_balance_accounts,
        body.inactive_accounts,
    ]
    .iter()
    .try_fold(0_u64, |sum, count| sum.checked_add(*count));

    if explained != Some(body.accounts_observed) {
        return Err("wallet counts do not add up".to_owned());
    }

    let mut unreadable = Vec::with_capacity(body.unreadable_accounts.len());

    let mut not_ready = Vec::new();

    for entry in &body.unreadable_accounts {
        if !is_currency(&entry.currency)
            || !is_hash(&entry.account_hash)
            || shown(&entry.reason, 120).is_empty()
        {
            return Err("invalid unreadable wallet entry".to_owned());
        }

        match (&entry.total, &entry.available, &entry.held) {
            (None, None, None) => {}

            (Some(total), Some(available), Some(held)) => {
                amounts(&entry.currency, total, available, held)?;
            }

            _ => return Err("invalid unreadable wallet entry".to_owned()),
        }

        if entry.reason == NOT_READY {
            not_ready.push(entry.currency.clone());
        }

        unreadable.push(entry.currency.clone());
    }

    Ok(Balances {
        environment,

        venue: body.venue,

        body_sha256: opened.body_sha256,

        observed_start_ms: body.observed_start_ms,

        observed_end_ms: body.observed_end_ms,

        holdings,

        cash_currency: body.cash_currency,

        cash,

        unreadable,

        not_ready,
    })
}

/// Check one wallet row. An empty wallet is never listed.
fn row(wallet: &Wallet, cash_currency: &str, cash: bool) -> Result<Holding, String> {
    if !is_currency(&wallet.currency)
        || !is_hash(&wallet.account_hash)
        || (wallet.currency == cash_currency) != cash
    {
        return Err("misplaced or invalid wallet row".to_owned());
    }

    amounts(
        &wallet.currency,
        &wallet.total,
        &wallet.available,
        &wallet.held,
    )
}

/// Three amounts of one wallet: plain decimals, a total that is not
/// zero and is exactly the available plus the held amount.
fn amounts(currency: &str, total: &str, available: &str, held: &str) -> Result<Holding, String> {
    let parsed = (
        Decimal::parse(total),
        Decimal::parse(available),
        Decimal::parse(held),
    );

    match parsed {
        (Some(total), Some(available), Some(held))
            if !total.is_zero() && total.is_sum_of(available, held) =>
        {
            Ok(Holding {
                currency: currency.to_owned(),

                total,

                available,
            })
        }

        _ => Err(format!("inconsistent {currency} wallet amounts")),
    }
}

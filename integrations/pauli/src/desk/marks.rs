//! Pauli's public top-of-book marks,
//! schema `pauli.desk-marks.v1`.
//!
//! A zero bid, a crossed book or a clock that runs backwards
//! means the file is damaged, and then no price from it is used.

use std::collections::BTreeSet;

use serde::Deserialize;

use super::decimal::Decimal;

use super::{Environment, envelope, is_label, shown};

pub(crate) const SCHEMA: &str = "pauli.desk-marks.v1";

const SOURCE: &str = "public-top-of-book";
const QUOTE: &str = "USD";
const MAX_PRODUCTS: usize = 16;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    environment: String,
    venue: String,
    source: String,
    quote_currency: String,
    observed_start_ms: u64,
    observed_end_ms: u64,
    marks: Vec<Mark>,
    unavailable: Vec<Unavailable>,
    accounting_posted: bool,
    trading_authorized: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    product: String,
    bid: String,
    ask: String,
    venue_time_ms: u64,
    requested_at_ms: u64,
    received_at_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unavailable {
    product: String,
    reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Quote {
    pub(crate) product: String,

    pub(crate) bid: Decimal,

    pub(crate) ask: Decimal,

    /// The earlier of the venue's book time and Pauli's
    /// request time.
    pub(crate) as_of_ms: u64,
}

/// A validated marks file.
#[derive(Debug)]
pub(crate) struct Marks {
    pub(crate) environment: Environment,

    pub(crate) venue: String,

    pub(crate) body_sha256: String,

    pub(crate) observed_start_ms: u64,

    pub(crate) observed_end_ms: u64,

    pub(crate) quotes: Vec<Quote>,

    /// Products Pauli asked for and could not price,
    /// with its reason.
    pub(crate) missing: Vec<(String, String)>,
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Marks, String> {
    let opened = envelope::open(bytes, SCHEMA)?;

    let body: Body = serde_json::from_value(opened.body)
        .map_err(|error| format!("unexpected layout: {}", shown(&error.to_string(), 120)))?;

    let environment =
        Environment::parse(&body.environment).ok_or("unknown environment".to_owned())?;

    if body.accounting_posted || body.trading_authorized {
        return Err("file claims authority riskrt does not accept".to_owned());
    }

    if !is_label(&body.venue) || body.source != SOURCE || body.quote_currency != QUOTE {
        return Err("invalid venue, source or quote currency".to_owned());
    }

    if body.observed_start_ms == 0 || body.observed_end_ms < body.observed_start_ms {
        return Err("invalid clock".to_owned());
    }

    let mut seen = BTreeSet::new();

    let mut quotes = Vec::with_capacity(body.marks.len());

    for mark in &body.marks {
        if !is_product(&mark.product) || !seen.insert(mark.product.as_str()) {
            return Err("invalid or repeated mark product".to_owned());
        }

        quotes.push(quote(mark).ok_or_else(|| format!("inconsistent {} mark", mark.product))?);
    }

    let mut missing = Vec::with_capacity(body.unavailable.len());

    for entry in &body.unavailable {
        let reason = shown(&entry.reason, 120);

        if !is_product(&entry.product) || !seen.insert(entry.product.as_str()) || reason.is_empty()
        {
            return Err("invalid or repeated unavailable product".to_owned());
        }

        missing.push((entry.product.clone(), reason));
    }

    if seen.is_empty() || seen.len() > MAX_PRODUCTS {
        return Err("file names no product or too many".to_owned());
    }

    Ok(Marks {
        environment,

        venue: body.venue,

        body_sha256: opened.body_sha256,

        observed_start_ms: body.observed_start_ms,

        observed_end_ms: body.observed_end_ms,

        quotes,

        missing,
    })
}

fn quote(mark: &Mark) -> Option<Quote> {
    let bid = Decimal::parse(&mark.bid)?;

    let ask = Decimal::parse(&mark.ask)?;

    if bid.is_zero()
        || !bid.at_most(ask)
        || mark.venue_time_ms == 0
        || mark.requested_at_ms == 0
        || mark.received_at_ms < mark.requested_at_ms
    {
        return None;
    }

    Some(Quote {
        product: mark.product.clone(),

        bid,

        ask,

        as_of_ms: mark.venue_time_ms.min(mark.requested_at_ms),
    })
}

/// A product is BASE-USD, with an upper-case base of at most
/// 16 characters.
fn is_product(text: &str) -> bool {
    text.strip_suffix(QUOTE)
        .and_then(|rest| rest.strip_suffix('-'))
        .is_some_and(super::is_currency)
}

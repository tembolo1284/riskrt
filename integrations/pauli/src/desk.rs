//! Read-only exposure summary for the trader desk.
//!
//! Pauli publishes two files for the desk: view-only wallet balances
//! (`pauli.desk-observation.v1`) and public top-of-book marks
//! (`pauli.desk-marks.v1`). This module reads both, values the
//! BTC, ETH and SOL holdings with riskrt's own exposure arithmetic,
//! measures them against explicit limits, and writes one file,
//! `riskrt.desk-exposure.v1`, for the desk to display.
//!
//! The summary is diagnostic.
//!
//! - It is built from venue-observed balances, not from a
//!   reconciled riskrt ledger.
//! - It never asserts a complete or idle portfolio.
//! - Holdings riskrt does not model are named, not valued.
//! - It reserves nothing and authorizes no order.
//!
//! Every amount stays an exact integer or decimal text.
//! Quantities round up to lots, marks round up to ticks and
//! values round up to cents, as riskrt-crypto requires.
//!
//! When asked, the summary also states what the holdings and
//! the cash are worth. That value is priced at the bid and
//! rounds down to cents, so the exposure never understates
//! and the value never overstates.

mod balances;
mod decimal;
mod document;
mod envelope;
mod exposure;
mod marks;
mod policy;

use std::error::Error;
use std::fmt;

pub use document::{
    AssetLine, Exposure, GrossLine, InputRef, Inputs, Outside, ParCash, PolicyRef, PortfolioLine,
    SCHEMA, UnitsRef, Valued,
};

pub use exposure::{FINE_UNITS, UNITS, assess, assess_valued, units};

pub use policy::POLICY_SCHEMA;

/// Why no summary was produced, or why a file was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The balances file cannot be read as Pauli wrote it.
    Balances,

    /// The marks file cannot be read as Pauli wrote it.
    Marks,

    /// The limits file is missing a rule or breaks one.
    Policy,

    /// The two Pauli files describe different places.
    Disagreement,

    /// Evidence is older than the policy allows.
    Stale,

    /// Evidence is dated after the assessment.
    Future,

    /// A value cannot be represented exactly.
    Arithmetic,

    /// An exposure file is damaged, edited or inconsistent.
    Document,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeskError {
    pub refusal: Refusal,

    pub reason: String,
}

impl DeskError {
    pub(crate) fn new(refusal: Refusal, reason: impl Into<String>) -> Self {
        Self {
            refusal,

            reason: reason.into(),
        }
    }
}

impl fmt::Display for DeskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.refusal {
            Refusal::Balances => "balances",
            Refusal::Marks => "marks",
            Refusal::Policy => "policy",
            Refusal::Disagreement => "inputs disagree",
            Refusal::Stale => "stale evidence",
            Refusal::Future => "future evidence",
            Refusal::Arithmetic => "arithmetic",
            Refusal::Document => "exposure file",
        };

        write!(f, "{what}: {}", self.reason)
    }
}

impl Error for DeskError {}

/// Where the evidence came from. A fixture is fictional
/// and is never presented as live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Environment {
    Live,
    Fixture,
}

impl Environment {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "live" => Some(Self::Live),
            "fixture" => Some(Self::Fixture),
            _ => None,
        }
    }

    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Fixture => "fixture",
        }
    }
}

/// Text from a file, cut to one printable line.
pub(crate) fn shown(text: &str, limit: usize) -> String {
    let mut out: String = text
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(limit)
        .collect();

    if text.chars().count() > limit {
        out.push_str("...");
    }

    out
}

pub(crate) fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

pub(crate) fn is_currency(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 16
        && text
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

pub(crate) fn is_label(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(unix)]
pub mod reconcile;

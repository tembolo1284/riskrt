//! Compare two pinned Pauli fixture files with a separate paper portfolio cut.
use super::{Environment, balances, decimal::Decimal, marks, policy::base};
use riskrt_crypto::{
    Asset,
    ledger::durable::paper::{PaperCoordinator, portfolio::*},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Independently retained file digests and one Pauli wallet hash per currency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub cut: Cut,
    pub usd: String,
    pub assets: BTreeMap<Asset, String>,
    pub wallet_sha256: [u8; 32],
    pub marks_sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub identity: Pin,
    pub risk: Report,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    File,
    Scope,
    Coverage,
    Clock,
    Amount,
    Price,
    Risk(Block),
}

use Error::*;

fn file(bytes: &[u8], pin: [u8; 32]) -> Result<Value, Error> {
    if bytes.len() > 65536 || <[u8; 32]>::from(Sha256::digest(bytes)) != pin {
        return Err(File);
    }
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| File)?;
    // Require Pauli's exact pretty encoding. Duplicate JSON members cannot survive this check.
    let mut canonical = serde_json::to_vec_pretty(&doc).map_err(|_| File)?;
    canonical.push(b'\n');
    if bytes != canonical {
        return Err(File);
    }
    Ok(doc)
}

fn amount(v: &Value, scale: u32) -> Result<u128, Error> {
    v.as_str()
        .and_then(Decimal::parse)
        .and_then(|a| a.exact_at(scale))
        .ok_or(Amount)
}
fn wallet(w: &Value, id: &str, total: u128, held: u128, scale: u32) -> Result<(), Error> {
    if w["account_hash"] != id {
        return Err(Scope);
    }
    if amount(&w["total"], scale)? != total
        || amount(&w["held"], scale)? != held
        || Some(amount(&w["available"], scale)?) != total.checked_sub(held)
    {
        return Err(Amount);
    }
    Ok(())
}

/// Whole Unix seconds. The independent collector still supplies order state,
/// completeness and outside exposure. No authority is inferred from wallet data.
pub fn review(
    book: &PaperCoordinator,
    p: &Pin,
    e: &Evidence,
    buy: &Buy,
    observation: &[u8],
    prices: &[u8],
    now: u64,
) -> Result<Review, Error> {
    let w = file(observation, p.wallet_sha256)?;
    let m = file(prices, p.marks_sha256)?;
    let a = balances::parse(observation).map_err(|_| File)?;
    let q = marks::parse(prices).map_err(|_| File)?;
    let body = &w["body"];
    let scope = &p.cut.scope;
    let portfolio = format!("{:x}", Sha256::digest(scope.portfolio_id.as_bytes()));
    if p.cut != e.cut
        || scope.venue != "coinbase-spot"
        || a.venue != scope.venue
        || q.venue != scope.venue
        || a.environment != Environment::Fixture
        || q.environment != Environment::Fixture
        || body["portfolio_hash"] != portfolio
        || body["cash_currency"] != "USD"
    {
        return Err(Scope);
    }
    let end = now.checked_mul(1000).ok_or(Clock)?;
    if a.observed_end_ms > end
        || q.observed_end_ms > end
        || a.observed_start_ms / 1000 != e.observed
    {
        return Err(Clock);
    }
    let n = p.assets.len();
    if !(1..=3).contains(&n)
        || e.rows.len() != n
        || a.holdings.len() != n
        || q.quotes.len() != n
        || !a.unreadable.is_empty()
        || !q.missing.is_empty()
        || body["inactive_accounts"] != 0
        || body["zero_balance_accounts"] != 0
        || body["cash"].as_array().map(Vec::len) != Some(1)
    {
        return Err(Coverage);
    }
    wallet(&body["cash"][0], &p.usd, e.cash, e.held, 18)?;
    let mut ids = BTreeSet::from([&p.usd]);
    for r in &e.rows {
        let id = p.assets.get(&r.asset).ok_or(Coverage)?;
        if !ids.insert(id) {
            return Err(Coverage);
        }
        let i = a
            .holdings
            .iter()
            .position(|h| h.currency == base(r.asset))
            .ok_or(Coverage)?;
        wallet(
            &body["positions"][i],
            id,
            r.settled,
            r.held,
            r.units.quantity_scale,
        )?;
        let j = q
            .quotes
            .iter()
            .position(|v| v.product == r.asset.product())
            .ok_or(Coverage)?;
        let quote = &q.quotes[j];
        let raw = &m["body"]["marks"][j];
        let ms = |k: &str| raw[k].as_u64().ok_or(Clock);
        let received = ms("received_at_ms")?;
        if ms("requested_at_ms")? < q.observed_start_ms
            || received > q.observed_end_ms
            || ms("venue_time_ms")? > received
            || quote.as_of_ms / 1000 != r.mark.observed_at
        {
            return Err(Clock);
        }
        let ticks = u128::from(r.mark.ticks) * u128::from(r.units.price_atoms);
        if quote.ask.exact_at(r.units.price_scale) != Some(ticks) {
            return Err(Price);
        }
    }
    let risk = book.portfolio_impact(&p.cut, e, buy, now).map_err(Risk)?;
    Ok(Review {
        identity: p.clone(),
        risk,
    })
}

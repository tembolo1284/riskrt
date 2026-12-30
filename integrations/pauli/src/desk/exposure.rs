//! Value the covered holdings and measure them against limits.
//!
//! The arithmetic is riskrt-crypto's own: `marked_exposure`,
//! `limit_utilization` and `concentration_bps`. This module only
//! turns Pauli's decimals into lots and ticks, always rounding
//! against the holder: quantities and marks up, available
//! inventory down.
//!
//! `summarize_portfolio` is not used. It requires a complete,
//! reconciled and idle snapshot, and venue-observed wallet
//! balances cannot support that assertion.

use std::collections::BTreeMap;

use riskrt_crypto::{
    Asset, AssetState, Reject, Units, concentration_bps, limit_utilization, marked_exposure,
};

use super::balances::{self, Balances};

use super::decimal::{Decimal, cents, usd};

use super::document::{
    AssetLine, BASIS, Exposure, GrossLine, InputRef, Inputs, Outside, ParCash, PolicyRef,
    PortfolioLine, QUOTE, UnitsRef, VALUATION, VALUE_AT, Valued,
};

use super::marks::{self, Marks};

use super::policy::{self, base};

use super::{DeskError, Environment, Refusal};

/// One lot is 0.00000001 of the base asset and one tick is
/// one cent, as in the rest of the Pauli adapter.
pub const UNITS: Units = Units {
    quantity_atoms: 1,

    quantity_scale: 8,

    price_atoms: 1,

    price_scale: 2,
};

/// The same lot with a tick of 0.000001 USD, for assets that
/// trade below or near a dollar. Rounding such a mark up to a
/// whole cent would overstate the position by a percent or more.
pub const FINE_UNITS: Units = Units {
    price_scale: 6,

    ..UNITS
};

/// The lots and ticks one asset is measured in.
pub const fn units(asset: Asset) -> Units {
    match asset {
        Asset::Btc | Asset::Eth | Asset::Sol => UNITS,

        Asset::Ada | Asset::Xrp | Asset::Link => FINE_UNITS,
    }
}

/// Build the exposure summary from Pauli's two desk files and
/// a limits file.
///
/// `wall_clock_ms` is the assessment time for live evidence.
/// Fixture evidence carries a fictional clock, so a fixture is
/// assessed at the end of its own observation instead.
///
/// Stale or future-dated balances refuse the whole summary.
/// A product whose wallet or mark cannot be used is reported
/// as unknown, and then no gross total is stated.
pub fn assess(
    balances: &[u8],
    marks: &[u8],
    policy: &[u8],
    wall_clock_ms: u64,
) -> Result<Exposure, DeskError> {
    build(balances, marks, policy, wall_clock_ms, false)
}

/// [`assess`], and also what the holdings and the cash are
/// worth.
///
/// The value prices holdings at the bid and rounds every
/// amount down to cents, so it never overstates. It is stated
/// only when every covered product and the cash are measured.
pub fn assess_valued(
    balances: &[u8],
    marks: &[u8],
    policy: &[u8],
    wall_clock_ms: u64,
) -> Result<Exposure, DeskError> {
    build(balances, marks, policy, wall_clock_ms, true)
}

fn build(
    balances: &[u8],
    marks: &[u8],
    policy: &[u8],
    wall_clock_ms: u64,
    valued: bool,
) -> Result<Exposure, DeskError> {
    let policy = policy::parse(policy).map_err(|reason| DeskError::new(Refusal::Policy, reason))?;

    let balances =
        balances::parse(balances).map_err(|reason| DeskError::new(Refusal::Balances, reason))?;

    let marks = marks::parse(marks).map_err(|reason| DeskError::new(Refusal::Marks, reason))?;

    if balances.environment != marks.environment {
        return Err(DeskError::new(
            Refusal::Disagreement,
            format!(
                "balances are {}, marks are {}",
                balances.environment.word(),
                marks.environment.word()
            ),
        ));
    }

    if balances.venue != marks.venue {
        return Err(DeskError::new(
            Refusal::Disagreement,
            "balances and marks name different venues",
        ));
    }

    let now_ms = match balances.environment {
        Environment::Live => wall_clock_ms,

        Environment::Fixture => balances.observed_end_ms.max(marks.observed_end_ms),
    };

    let max_age_ms = policy.max_age_seconds.saturating_mul(1_000);

    match age_ms(balances.observed_start_ms, now_ms) {
        None => {
            return Err(DeskError::new(
                Refusal::Future,
                "balances are dated after the assessment",
            ));
        }

        Some(age) if age > max_age_ms => {
            return Err(DeskError::new(
                Refusal::Stale,
                format!(
                    "balances are {} seconds old, the limit is {}",
                    age / 1_000,
                    policy.max_age_seconds
                ),
            ));
        }

        Some(_) => {}
    }

    let mut assets = Vec::with_capacity(policy.limits.len());

    let mut evidence_as_of_ms = balances.observed_start_ms;

    for (&asset, &limit_cents) in &policy.limits {
        let line = match evidence(asset, &balances, &marks, now_ms, max_age_ms)? {
            Ok(found) => {
                let as_of_ms = balances.observed_start_ms.min(found.mark_as_of_ms);

                evidence_as_of_ms = evidence_as_of_ms.min(as_of_ms);

                measure(
                    asset,
                    found.total,
                    found.available,
                    found.bid,
                    found.ask,
                    as_of_ms,
                    limit_cents,
                )?
            }

            Err(reason) => AssetLine::Unknown {
                product: asset.product().to_owned(),

                limit_usd: usd(limit_cents),

                reason,
            },
        };

        assets.push(line);
    }

    let gross = gross(&mut assets, policy.max_gross_cents)?;

    let outside = outside(&balances, &policy.limits);

    let portfolio = if valued {
        Some(value(&assets, funds(&balances, &policy)?, &outside)?)
    } else {
        None
    };

    Ok(Exposure {
        environment: balances.environment.word().to_owned(),

        venue: balances.venue.clone(),

        basis: BASIS.to_owned(),

        quote_currency: QUOTE.to_owned(),

        valuation: VALUATION.to_owned(),

        assessed_at_ms: now_ms,

        evidence_as_of_ms,

        max_age_seconds: policy.max_age_seconds,

        policy: PolicyRef {
            version: policy.version,

            sha256: policy.sha256.clone(),
        },

        inputs: Inputs {
            balances: InputRef {
                body_sha256: balances.body_sha256.clone(),

                observed_start_ms: balances.observed_start_ms,

                observed_end_ms: balances.observed_end_ms,
            },

            marks: InputRef {
                body_sha256: marks.body_sha256.clone(),

                observed_start_ms: marks.observed_start_ms,

                observed_end_ms: marks.observed_end_ms,
            },
        },

        units: UnitsRef {
            quantity_scale: UNITS.quantity_scale,

            price_scale: UNITS.price_scale,
        },

        assets,

        gross,

        portfolio,

        outside,

        complete_and_idle: false,

        accounting_posted: false,

        trading_authorized: false,
    })
}

/// Milliseconds from `then` to `now`, or `None` when `then`
/// is in the future.
fn age_ms(then: u64, now: u64) -> Option<u64> {
    now.checked_sub(then)
}

struct Found {
    total: Decimal,

    available: Decimal,

    bid: Decimal,

    ask: Decimal,

    mark_as_of_ms: u64,
}

/// Collect one product's wallets and mark.
///
/// The inner error is the reason the product is unknown.
fn evidence(
    asset: Asset,
    balances: &Balances,
    marks: &Marks,
    now_ms: u64,
    max_age_ms: u64,
) -> Result<Result<Found, String>, DeskError> {
    let currency = base(asset);

    let product = asset.product();

    if balances.not_ready.iter().any(|entry| entry == currency) {
        return Ok(Err(format!(
            "the venue reports the {currency} wallet as not ready"
        )));
    }

    if balances.unreadable.iter().any(|entry| entry == currency) {
        return Ok(Err(format!("pauli could not read the {currency} wallet")));
    }

    let Some(quote) = marks.quotes.iter().find(|quote| quote.product == product) else {
        let reason = marks
            .missing
            .iter()
            .find(|(missing, _)| missing == product)
            .map_or_else(
                || format!("pauli published no {product} mark"),
                |(_, reason)| format!("pauli has no {product} price: {reason}"),
            );

        return Ok(Err(reason));
    };

    match age_ms(quote.as_of_ms, now_ms) {
        None => {
            return Ok(Err(format!(
                "the {product} mark is dated after the assessment"
            )));
        }

        Some(age) if age > max_age_ms => {
            return Ok(Err(format!(
                "the {product} mark is {} seconds old, the limit is {}",
                age / 1_000,
                max_age_ms / 1_000
            )));
        }

        Some(_) => {}
    }

    let mut total = Decimal::ZERO;

    let mut available = Decimal::ZERO;

    for holding in &balances.holdings {
        if holding.currency == currency {
            total = total.checked_add(holding.total).ok_or_else(overflow)?;

            available = available
                .checked_add(holding.available)
                .ok_or_else(overflow)?;
        }
    }

    Ok(Ok(Found {
        total,

        available,

        bid: quote.bid,

        ask: quote.ask,

        mark_as_of_ms: quote.as_of_ms,
    }))
}

fn overflow() -> DeskError {
    DeskError::new(Refusal::Arithmetic, "a value cannot be represented")
}

fn rejected(reject: Reject) -> DeskError {
    DeskError::new(Refusal::Arithmetic, format!("riskrt rejected: {reject}"))
}

fn bps(value: u128) -> Result<u64, DeskError> {
    u64::try_from(value).map_err(|_| overflow())
}

/// Measure one product. The concentration is filled in by
/// [`gross`] once every product is known.
pub(crate) fn measure(
    asset: Asset,
    total: Decimal,
    available: Decimal,
    bid: Decimal,
    ask: Decimal,
    as_of_ms: u64,
    limit_cents: u128,
) -> Result<AssetLine, DeskError> {
    if bid.is_zero() || !bid.at_most(ask) || !available.at_most(total) {
        return Err(DeskError::new(
            Refusal::Arithmetic,
            format!("inconsistent {} evidence", asset.product()),
        ));
    }

    let lots = |value: Option<u128>| {
        value
            .and_then(|lots| u64::try_from(lots).ok())
            .ok_or_else(overflow)
    };

    let units = units(asset);

    let position_lots = lots(total.ceil_at(units.quantity_scale))?;

    let available_lots = lots(available.floor_at(units.quantity_scale))?;

    let mark_ticks = lots(ask.ceil_at(units.price_scale))?;

    let exposure = marked_exposure(
        asset,
        &AssetState {
            units,

            position_lots,

            available_lots,

            mark_ticks,

            mark_observed_at: as_of_ms / 1_000,
        },
    )
    .map_err(rejected)?;

    let limit = limit_utilization(exposure.marked_position_cents, limit_cents).map_err(rejected)?;

    Ok(AssetLine::Measured {
        product: asset.product().to_owned(),

        total: total.text(),

        available: available.text(),

        position_lots,

        bid: bid.text(),

        ask: ask.text(),

        mark_ticks,

        price_scale: finer_tick(units)?,

        as_of_ms,

        marked_usd: usd(limit.used_cents),

        limit_usd: usd(limit.limit_cents),

        utilization_bps: bps(limit.utilization_bps)?,

        headroom_usd: usd(limit.headroom_cents),

        excess_usd: usd(limit.excess_cents),

        breached: limit.is_breached(),

        concentration_bps: None,
    })
}

/// The price scale a line states: none for the file's own tick,
/// the scale itself for a finer one.
fn finer_tick(units: Units) -> Result<Option<u8>, DeskError> {
    if units.price_scale == UNITS.price_scale {
        return Ok(None);
    }

    u8::try_from(units.price_scale)
        .map(Some)
        .map_err(|_| overflow())
}

/// Total the measured lines against the gross limit and set
/// every line's concentration.
///
/// When any covered product is unknown, no total is stated
/// and no concentration is set.
pub(crate) fn gross(
    assets: &mut [AssetLine],
    max_gross_cents: u128,
) -> Result<GrossLine, DeskError> {
    let unknown = assets.iter().filter(|line| !line.is_measured()).count();

    for line in assets.iter_mut() {
        if let AssetLine::Measured {
            concentration_bps, ..
        } = line
        {
            *concentration_bps = None;
        }
    }

    if unknown > 0 {
        return Ok(GrossLine::Unknown {
            limit_usd: usd(max_gross_cents),

            reason: format!(
                "{unknown} of {} covered products could not be measured",
                assets.len()
            ),
        });
    }

    let mut marked = Vec::with_capacity(assets.len());

    let mut total = 0_u128;

    for line in assets.iter() {
        if let AssetLine::Measured { marked_usd, .. } = line {
            let value = cents(marked_usd).ok_or_else(overflow)?;

            total = total.checked_add(value).ok_or_else(overflow)?;

            marked.push(value);
        }
    }

    for (line, value) in assets.iter_mut().zip(marked) {
        if let AssetLine::Measured {
            concentration_bps, ..
        } = line
        {
            *concentration_bps = Some(bps(concentration_bps_of(value, total)?)?);
        }
    }

    let limit = limit_utilization(total, max_gross_cents).map_err(rejected)?;

    Ok(GrossLine::Measured {
        marked_usd: usd(limit.used_cents),

        limit_usd: usd(limit.limit_cents),

        utilization_bps: bps(limit.utilization_bps)?,

        headroom_usd: usd(limit.headroom_cents),

        excess_usd: usd(limit.excess_cents),

        breached: limit.is_breached(),
    })
}

/// The cash wallets' total, or the reason it cannot be stated.
fn cash(balances: &Balances) -> Result<Result<Decimal, String>, DeskError> {
    let currency = balances.cash_currency.as_str();

    if currency != QUOTE {
        return Ok(Err(format!("cash is held in {currency}, not {QUOTE}")));
    }

    if balances.not_ready.iter().any(|entry| entry == currency) {
        return Ok(Err(format!(
            "the venue reports the {currency} wallet as not ready"
        )));
    }

    if balances.unreadable.iter().any(|entry| entry == currency) {
        return Ok(Err(format!("pauli could not read the {currency} wallet")));
    }

    let mut total = Decimal::ZERO;

    for holding in &balances.cash {
        total = total.checked_add(holding.total).ok_or_else(overflow)?;
    }

    Ok(Ok(total))
}

/// The cash, and each wallet the policy counts as cash at par
/// in currency order.
pub(crate) type Funds = (Decimal, Vec<(String, Decimal)>);

/// The cash and the cash at par, or the reason one of them
/// cannot be stated.
fn funds(
    balances: &Balances,
    policy: &policy::ExposurePolicy,
) -> Result<Result<Funds, String>, DeskError> {
    let cash = match cash(balances)? {
        Ok(cash) => cash,

        Err(reason) => return Ok(Err(reason)),
    };

    let mut par = Vec::with_capacity(policy.cash_at_par.len());

    for currency in &policy.cash_at_par {
        if balances.not_ready.contains(currency) {
            return Ok(Err(format!(
                "the venue reports the {currency} wallet as not ready"
            )));
        }

        if balances.unreadable.contains(currency) {
            return Ok(Err(format!("pauli could not read the {currency} wallet")));
        }

        let mut total = Decimal::ZERO;

        for holding in &balances.holdings {
            if holding.currency == *currency {
                total = total.checked_add(holding.total).ok_or_else(overflow)?;
            }
        }

        par.push((currency.clone(), total));
    }

    Ok(Ok((cash, par)))
}

/// Value the measured lines at the bid, add the cash, and
/// add each wallet counted at par at one dollar a unit.
///
/// Every amount rounds down to cents before they are added.
/// When any covered product is unknown, or the cash or a
/// wallet counted at par is, no value is stated.
pub(crate) fn value(
    assets: &[AssetLine],
    funds: Result<Funds, String>,
    outside: &[Outside],
) -> Result<PortfolioLine, DeskError> {
    let unknown = assets.iter().filter(|line| !line.is_measured()).count();

    if unknown > 0 {
        return Ok(PortfolioLine::Unknown {
            reason: format!(
                "{unknown} of {} covered products could not be measured",
                assets.len()
            ),
        });
    }

    let (cash, par) = match funds {
        Ok(funds) => funds,

        Err(reason) => return Ok(PortfolioLine::Unknown { reason }),
    };

    let cash_cents = cash.floor_at(2).ok_or_else(overflow)?;

    let mut par_cash = Vec::with_capacity(par.len());

    let mut par_cents = 0_u128;

    for (currency, total) in &par {
        let cents = total.floor_at(2).ok_or_else(overflow)?;

        par_cents = par_cents.checked_add(cents).ok_or_else(overflow)?;

        par_cash.push(ParCash {
            currency: currency.clone(),

            total: total.text(),

            value_usd: usd(cents),
        });
    }

    let unvalued_wallets = outside
        .iter()
        .filter(|entry| !par.iter().any(|(currency, _)| *currency == entry.currency))
        .count() as u64;

    let mut holdings = Vec::with_capacity(assets.len());

    let mut holdings_cents = 0_u128;

    for line in assets {
        if let AssetLine::Measured {
            product,
            total,
            bid,
            ..
        } = line
        {
            let cents = Decimal::parse(total)
                .zip(Decimal::parse(bid))
                .and_then(|(total, bid)| total.checked_mul(bid))
                .and_then(|value| value.floor_at(2))
                .ok_or_else(overflow)?;

            holdings_cents = holdings_cents.checked_add(cents).ok_or_else(overflow)?;

            holdings.push(Valued {
                product: product.clone(),

                value_usd: usd(cents),
            });
        }
    }

    let net_cents = holdings_cents
        .checked_add(cash_cents)
        .and_then(|cents| cents.checked_add(par_cents))
        .ok_or_else(overflow)?;

    Ok(PortfolioLine::Measured {
        valuation: VALUE_AT.to_owned(),

        cash: cash.text(),

        cash_usd: usd(cash_cents),

        holdings,

        holdings_usd: usd(holdings_cents),

        par_cash_usd: (!par_cash.is_empty()).then(|| usd(par_cents)),

        par_cash,

        net_usd: usd(net_cents),

        unvalued_wallets,
    })
}

fn concentration_bps_of(asset_cents: u128, gross_cents: u128) -> Result<u128, DeskError> {
    concentration_bps(asset_cents, gross_cents).map_err(rejected)
}

/// Wallets that no number in the summary covers.
fn outside(balances: &Balances, limits: &BTreeMap<Asset, u128>) -> Vec<Outside> {
    let covered: Vec<&str> = limits.keys().map(|asset| base(*asset)).collect();

    let modelled: Vec<&str> = Asset::ALL.into_iter().map(base).collect();

    let mut found = BTreeMap::new();

    for holding in &balances.holdings {
        let currency = holding.currency.as_str();

        if covered.contains(&currency) {
            continue;
        }

        let reason = if modelled.contains(&currency) {
            "no limit in the policy"
        } else {
            "not modelled by riskrt"
        };

        found.insert(currency, reason);
    }

    for currency in &balances.unreadable {
        if !covered.contains(&currency.as_str()) {
            let reason = if balances.not_ready.contains(currency) {
                "wallet not ready"
            } else {
                "wallet unreadable"
            };

            found.insert(currency.as_str(), reason);
        }
    }

    found
        .into_iter()
        .map(|(currency, reason)| Outside {
            currency: currency.to_owned(),

            reason: reason.to_owned(),
        })
        .collect()
}

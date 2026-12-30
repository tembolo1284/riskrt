use super::{Cut, Error, Movement, Payment, Result, Statement};
use riskrt_crypto::{USD_SCALE, basis::carry::MAX_FUNDING_EVENTS, funding::State};
use std::{
    fmt::Display,
    str::{FromStr, Split},
};

fn id(s: &str) -> Result<String> {
    if s.is_empty() || s.len() > 128 || !s.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Format);
    }
    Ok(s.to_owned())
}
fn field<'a>(f: &mut Split<'a, char>) -> Result<&'a str> {
    f.next().ok_or(Error::Format)
}
fn number<T: FromStr + Display>(f: &mut Split<'_, char>) -> Result<T> {
    let s = field(f)?;
    if s.len() > 40 {
        return Err(Error::Format);
    }
    let n = s.parse::<T>().map_err(|_| Error::Format)?;
    if n.to_string() != s {
        return Err(Error::Format);
    }
    Ok(n)
}
fn payment(f: &mut Split<'_, char>) -> Result<Payment> {
    Ok(Payment {
        start: number(f)?,
        end: number(f)?,
        id: id(field(f)?)?,
        usd_atoms: number(f)?,
    })
}

fn parse<T>(
    history: u128,
    c: &Cut,
    bytes: &[u8],
    role: &str,
    source: u64,
    row: fn(&mut Split<'_, char>) -> Result<T>,
) -> Result<Option<Statement<T>>> {
    let w = &c.window;
    let s = &w.scope;
    let k = &w.contract;
    let u = k.units;
    let header = format!(
        "R11S1 {role} {history} {} {} paper {} {} {} {} {} perp {} {} {} {} {} {} {} USD {USD_SCALE}",
        c.funding_source,
        c.cash_source,
        s.venue,
        s.account_id,
        s.portfolio_id,
        k.instrument_id.product_id,
        k.asset.product(),
        u.quantity_atoms,
        u.quantity_scale,
        u.price_atoms,
        u.price_scale,
        w.after,
        w.through,
        w.interval
    );
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Format)?;
    let mut lines = text.strip_suffix('\n').ok_or(Error::Format)?.split('\n');
    if lines.next() != Some(header.as_str()) {
        return Err(Error::Binding);
    }
    let mut f = lines.next().ok_or(Error::Format)?.split(' ');
    let notice = match field(&mut f)? {
        "settled" => false,
        "correction" | "reversal" => true,
        _ => return Err(Error::Format),
    };
    let count: usize = number(&mut f)?;
    if count == 0 || count > 2 * MAX_FUNDING_EVENTS {
        return Err(Error::Size);
    }
    let debit = number(&mut f)?;
    let credit = number(&mut f)?;
    if f.next().is_some() {
        return Err(Error::Format);
    }
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let mut f = lines.next().ok_or(Error::Format)?.split(' ');
        rows.push(row(&mut f)?);
        if f.next().is_some() {
            return Err(Error::Format);
        }
    }
    if lines.next().is_some() {
        return Err(Error::Format);
    }
    if notice {
        return Ok(None);
    }
    Ok(Some(Statement {
        window: w.clone(),
        source,
        currency: "USD".into(),
        scale: USD_SCALE,
        state: State::Settled,
        debit,
        credit,
        rows,
    }))
}
pub(super) fn payments(h: u128, c: &Cut, b: &[u8]) -> Result<Option<Statement<Payment>>> {
    parse(h, c, b, "funding", c.funding_source, payment)
}
pub(super) fn movements(h: u128, c: &Cut, b: &[u8]) -> Result<Option<Statement<Movement>>> {
    parse(h, c, b, "cash", c.cash_source, |f| {
        Ok(Movement {
            payment: payment(f)?,
            id: id(field(f)?)?,
        })
    })
}

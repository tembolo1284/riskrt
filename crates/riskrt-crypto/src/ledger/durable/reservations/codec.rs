use super::{Error, Result};
use crate::basis::{BasisChange, BasisPhase, carry::CollateralCase};
use crate::collateral::{Action, Event, Opening, Package, View};
use crate::{Asset, LinearInstrumentId};
use std::io::Read;

macro_rules! put {
    ($b:expr, $($x:expr),+ $(,)?) => {
        $($b.extend_from_slice(&($x).to_le_bytes());)+
    };
}
pub(super) use put;

pub(super) fn text(b: &mut Vec<u8>, s: &str) {
    put!(b, s.len() as u64);
    b.extend_from_slice(s.as_bytes());
}

pub(super) fn asset(a: Asset) -> u8 {
    match a {
        Asset::Btc => 1,
        Asset::Eth => 2,
        Asset::Sol => 3,
        Asset::Ada => 4,
        Asset::Xrp => 5,
        Asset::Link => 6,
    }
}

/// The asset a tag names, the inverse of `asset`.
pub(super) fn asset_of(tag: u8) -> Option<Asset> {
    match tag {
        1 => Some(Asset::Btc),
        2 => Some(Asset::Eth),
        3 => Some(Asset::Sol),
        4 => Some(Asset::Ada),
        5 => Some(Asset::Xrp),
        6 => Some(Asset::Link),
        _ => None,
    }
}

// Immutable scope, venue and input versions are bound by both headers.
pub(super) fn command(e: &Event) -> Vec<u8> {
    let mut b = Vec::new();
    let p = &e.package;
    let c = &p.change;
    put!(b, e.sequence, e.at);
    text(&mut b, &p.id);
    b.push(asset(c.asset));
    text(&mut b, &c.instrument_id.product_id);
    put!(b, c.spot_lots_delta, c.contracts_delta, p.spot_limit_ticks);
    match &e.action {
        Action::Reserve => b.push(1),
        Action::Freeze => b.push(2),
        // Receipt marker only. Never admit as a standalone pool command.
        Action::ReconcilePaper => b.push(4),
        Action::ReleaseUnsent(proof) => {
            b.push(3);
            text(&mut b, proof);
        }
    }
    b
}

pub(super) fn take<const N: usize>(r: &mut &[u8]) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    r.read_exact(&mut bytes).map_err(|_| Error::InvalidRecord)?;
    Ok(bytes)
}

pub(super) fn string(r: &mut &[u8]) -> Result<String> {
    let n = u64::from_le_bytes(take(r)?);
    if !(1..=128).contains(&n) {
        return Err(Error::InvalidRecord);
    }
    let (head, tail) = r.split_at_checked(n as usize).ok_or(Error::InvalidRecord)?;
    *r = tail;
    Ok(std::str::from_utf8(head)
        .map_err(|_| Error::InvalidRecord)?
        .to_owned())
}

pub(super) fn decode(mut r: &[u8], o: &Opening) -> Result<Event> {
    let sequence = u64::from_le_bytes(take(&mut r)?);
    let at = u64::from_le_bytes(take(&mut r)?);
    let id = string(&mut r)?;
    let asset = asset_of(take::<1>(&mut r)?[0]).ok_or(Error::InvalidRecord)?;
    let change = BasisChange {
        asset,
        instrument_id: LinearInstrumentId::new(&o.scope.venue, string(&mut r)?),
        spot_lots_delta: i64::from_le_bytes(take(&mut r)?),
        contracts_delta: i64::from_le_bytes(take(&mut r)?),
    };
    let package = Package {
        scope: o.scope.clone(),
        id,
        universe_version: o.universe.version,
        snapshot_version: o.snapshot.version,
        change,
        spot_limit_ticks: u64::from_le_bytes(take(&mut r)?),
    };
    let action = match take::<1>(&mut r)?[0] {
        1 => Action::Reserve,
        2 => Action::Freeze,
        3 => Action::ReleaseUnsent(string(&mut r)?),
        _ => return Err(Error::InvalidRecord),
    };
    if !r.is_empty() {
        return Err(Error::InvalidRecord);
    }
    Ok(Event {
        sequence,
        at,
        package,
        action,
    })
}

// The receipt also contains its exact command, including any release reference.
pub(super) fn balances(b: &mut Vec<u8>, v: &View) {
    put!(
        b,
        v.sequence,
        v.at,
        v.valid_until,
        v.cash_free_atoms,
        v.baseline_collateral_atoms,
        v.collateral_free_atoms,
        v.free_lots.len() as u64
    );
    for (&a, &lots) in &v.free_lots {
        b.push(asset(a));
        put!(b, lots);
    }
    let Some(h) = &v.active else {
        b.push(0);
        return;
    };
    b.push(1);
    put!(
        b,
        h.purchase_atoms,
        h.fee_atoms,
        h.sell_lots,
        h.extra_collateral_atoms
    );
    b.push(u8::from(h.frozen));
    b.push(match h.phase {
        BasisPhase::Baseline => 0,
        BasisPhase::SpotOnly => 1,
        BasisPhase::LinearOnly => 2,
        BasisPhase::Both => 3,
    });
    let s = &h.stress;
    match &s.case {
        CollateralCase::Unshocked => b.push(0),
        CollateralCase::Scenario(name) => {
            b.push(1);
            text(b, name);
        }
    }
    put!(
        b,
        s.gross_derivative_cents,
        s.variation_loss_cents,
        s.funding_reserve_cents,
        s.buffer_cents,
        s.initial_margin_cents,
        s.maintenance_margin_cents,
        s.available_cents,
        s.initial_required_cents,
        s.maintenance_required_cents,
        s.initial_shortfall_cents,
        s.maintenance_shortfall_cents
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_keeps_its_tag() {
        for (value, tag) in Asset::ALL.into_iter().zip(1_u8..) {
            assert_eq!(asset(value), tag);
            assert_eq!(asset_of(tag), Some(value));
        }
        for tag in [0, 7, 255] {
            assert_eq!(asset_of(tag), None);
        }
    }
}

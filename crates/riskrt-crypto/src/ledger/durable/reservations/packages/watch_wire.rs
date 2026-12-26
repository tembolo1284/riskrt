use super::super::codec::{asset, put, take};
use super::{
    Approval, Error, ExposureLimits, ExposureReview, Progress, Result, SpotMark, activity,
};
use crate::Asset;

pub(super) const TAG: &[u8; 4] = b"R10M";

pub(super) fn pin(h: &mut Vec<u8>, l: ExposureLimits) {
    h.extend(b"R10P");
    h.push(asset(l.asset));
    put!(
        h,
        l.max_base_atoms,
        l.max_usd_cents,
        l.max_duration_ns,
        l.max_mark_age_ns
    );
}
pub(super) fn encode(
    a: &Approval,
    p: &Progress,
    x: &ExposureReview,
    gap: bool,
) -> (Vec<u8>, Vec<u8>) {
    let mut c = TAG.to_vec();
    put!(c, x.now_ns);
    c.push(u8::from(gap));
    if let Some(m) = x.mark {
        c.push(asset(m.asset));
        put!(c, m.ticks, m.at_ns);
    } else {
        c.push(0)
    }
    c.extend(activity::package(a.request(), a.reservation(), p).1);
    let mut r = c.clone();
    put!(r, x.net_base_atoms, x.peak_base_atoms, x.longest_ns);
    for field in [x.current_cents, x.peak_cents, x.since_ns.map(u128::from)] {
        r.push(u8::from(field.is_some()));
        put!(r, field.unwrap_or_default());
    }
    let b = x.alerts;
    r.extend([b.size, b.usd, b.duration, b.market, b.uncertain].map(u8::from));
    (c, r)
}

pub(super) fn decode(c: &[u8]) -> Result<(u64, Option<SpotMark>, bool)> {
    let mut s = c.strip_prefix(TAG).ok_or(Error::InvalidRecord)?;
    let ns = u64::from_le_bytes(take(&mut s)?);
    let gap = match take(&mut s)? {
        [1] => true,
        [0] => false,
        _ => return Err(Error::InvalidRecord),
    };
    let id = match take(&mut s)? {
        [0] => None,
        [1] => Some(Asset::Btc),
        [2] => Some(Asset::Eth),
        [3] => Some(Asset::Sol),
        _ => return Err(Error::InvalidRecord),
    };
    let mark = if let Some(asset) = id {
        Some(SpotMark {
            asset,
            ticks: u64::from_le_bytes(take(&mut s)?),
            at_ns: u64::from_le_bytes(take(&mut s)?),
        })
    } else {
        None
    };
    Ok((ns, mark, gap))
}

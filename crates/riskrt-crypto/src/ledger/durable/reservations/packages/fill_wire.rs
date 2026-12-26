use super::super::codec::{put, take};
use super::{Approval, Error, PairExposure, PairFill, Progress, Result, Role, activity};

pub(super) const TAG: &[u8; 4] = b"R10F";

pub(super) fn encode(
    a: &Approval,
    p: &Progress,
    role: Role,
    f: PairFill,
    x: PairExposure,
) -> (Vec<u8>, Vec<u8>) {
    let mut c = TAG.to_vec();
    c.push(match role {
        Role::Spot => 1,
        Role::Linear => 2,
    });
    c.push(u8::from(f.taker));
    put!(
        c,
        p.at,
        f.order_id,
        f.match_id,
        f.qty,
        f.ticks,
        f.leaves,
        f.timestamp_ns
    );
    c.extend(activity::package(a.request(), a.reservation(), p).1);
    let mut r = c.clone();
    for t in [x.spot, x.linear] {
        put!(r, t.filled, t.remaining, t.signed_base_atoms, t.quote_atoms);
    }
    put!(r, x.unmatched_base_atoms);
    (c, r)
}

// The complete approval, progress and receipt suffix are regenerated on replay.
pub(super) fn decode(c: &[u8]) -> Result<(Role, PairFill, u64)> {
    let mut s = c.strip_prefix(TAG).ok_or(Error::InvalidRecord)?;
    let role = match take(&mut s)? {
        [1] => Role::Spot,
        [2] => Role::Linear,
        _ => return Err(Error::InvalidRecord),
    };
    let taker = match take(&mut s)? {
        [0] => false,
        [1] => true,
        _ => return Err(Error::InvalidRecord),
    };
    let mut read = || take(&mut s).map(u64::from_le_bytes);
    let at = read()?;
    let f = PairFill {
        order_id: read()?,
        match_id: read()?,
        qty: read()?,
        ticks: read()?,
        leaves: read()?,
        timestamp_ns: read()?,
        taker,
    };
    Ok((role, f, at))
}

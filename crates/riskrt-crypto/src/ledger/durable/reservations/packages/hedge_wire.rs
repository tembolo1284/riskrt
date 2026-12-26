use super::super::codec::{put, string, take, text};
use super::{
    Approval, Error, HedgeRecord, HedgeRequest, Progress, Result, Role, SpotMark, activity,
};

pub(super) const TAG: &[u8; 4] = b"R10D";
pub(super) fn encode(row: &HedgeRecord, p: &Progress) -> (Vec<u8>, Vec<u8>) {
    let h = &row.approval;
    let q = &h.request;
    let a = &h.parent;
    let mut c = TAG.to_vec();
    let ns = row.used.as_ref().map_or(h.at_ns, |u| u.at_ns);
    put!(
        c,
        ns,
        q.review_sequence,
        q.signed_quantity,
        q.limit_ticks,
        q.expires_ns,
        q.spot.ticks,
        q.spot.at_ns,
        q.linear_ticks,
        q.linear_at_ns
    );
    c.push(match q.role {
        Role::Spot => 0,
        Role::Linear => 1,
    });
    if let Some(u) = &row.used {
        c.push(1);
        text(&mut c, &u.attempt_id)
    } else {
        c.push(0)
    }
    c.extend(activity::package(a.request(), a.reservation(), p).1);
    let mut r = c.clone();
    put!(
        r,
        h.sequence,
        h.at_ns,
        h.review.net_base_atoms,
        h.residual_atoms,
        h.projected_gross_cents,
        h.required_collateral_cents
    );
    if let Some(u) = &row.used {
        put!(r, u.sequence);
    }
    (c, r)
}
pub(super) fn decode(a: &Approval, c: &[u8]) -> Result<(HedgeRequest, Option<String>, u64)> {
    let mut s = c.strip_prefix(TAG).ok_or(Error::InvalidRecord)?;
    let change = &a.request().package.change;
    let mut num = || take(&mut s).map(u64::from_le_bytes);
    let ns = num()?;
    let review_sequence = num()?;
    let signed_quantity = num()?.cast_signed();
    let limit_ticks = num()?;
    let expires_ns = num()?;
    let spot = SpotMark {
        asset: change.asset,
        ticks: num()?,
        at_ns: num()?,
    };
    let linear_ticks = num()?;
    let linear_at_ns = num()?;
    let role = match take(&mut s)? {
        [0] => Role::Spot,
        [1] => Role::Linear,
        _ => return Err(Error::InvalidRecord),
    };
    let id = match take(&mut s)? {
        [0] => None,
        [1] => Some(string(&mut s)?),
        _ => return Err(Error::InvalidRecord),
    };
    Ok((
        HedgeRequest {
            review_sequence,
            role,
            signed_quantity,
            limit_ticks,
            expires_ns,
            spot,
            linear_id: change.instrument_id.clone(),
            linear_ticks,
            linear_at_ns,
        },
        id,
        ns,
    ))
}

//! R9A version 1. Receipt = canonical command, exclusive deadline, balances.
use super::super::codec::{self, put, string, take, text};
use super::{Error, Leg, Request, Result};
use crate::collateral::{Event, Opening, Record};

pub(super) fn encode(r: &Request, row: &Record) -> (Vec<u8>, Vec<u8>) {
    let mut c = Vec::new();
    put!(
        c,
        r.version,
        r.history,
        r.policy_version,
        r.proposed_at,
        r.requested_expires_at,
        r.linear_limit_ticks
    );
    c.extend_from_slice(&r.proposal_digest);
    text(&mut c, &r.proposal_id);
    for l in [&r.spot, &r.linear] {
        text(&mut c, &l.leg_id);
        text(&mut c, &l.client_order_id);
        c.push(u8::from(l.post_only));
    }
    c.extend(codec::command(&row.event));
    let mut b = c.clone();
    put!(b, r.requested_expires_at.min(row.after.valid_until));
    codec::balances(&mut b, &row.after);
    (c, b)
}
fn leg(s: &mut &[u8]) -> Result<Leg> {
    Ok(Leg {
        leg_id: string(s)?,
        client_order_id: string(s)?,
        post_only: match take(s)? {
            [0] => false,
            [1] => true,
            _ => return Err(Error::InvalidRecord),
        },
    })
}
pub(super) fn decode(mut s: &[u8], o: &Opening) -> Result<(Request, Event)> {
    let version = u16::from_le_bytes(take(&mut s)?);
    let history = u128::from_le_bytes(take(&mut s)?);
    let policy_version = u64::from_le_bytes(take(&mut s)?);
    let proposed_at = u64::from_le_bytes(take(&mut s)?);
    let requested_expires_at = u64::from_le_bytes(take(&mut s)?);
    let linear_limit_ticks = u64::from_le_bytes(take(&mut s)?);
    let proposal_digest = take(&mut s)?;
    let proposal_id = string(&mut s)?;
    let spot = leg(&mut s)?;
    let linear = leg(&mut s)?;
    let e = codec::decode(s, o)?;
    Ok((
        Request {
            version,
            history,
            policy_version,
            proposed_at,
            requested_expires_at,
            linear_limit_ticks,
            proposal_digest,
            proposal_id,
            spot,
            linear,
            package: e.package.clone(),
        },
        e,
    ))
}

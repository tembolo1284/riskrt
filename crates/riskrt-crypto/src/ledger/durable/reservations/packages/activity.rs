//! R9L1 extends the existing three streams with strictly tagged leg events.
use super::super::codec::{put, string, take, text};
use super::{Approval, Error, Progress, Record, Request, Result, Role, wire};

pub(super) const TAG: &[u8; 4] = b"R9L1";
pub(super) struct Step {
    pub at: u64,
    pub role: Role,
    pub attempt: String,
    pub proof: Option<String>,
}

fn progress(out: &mut Vec<u8>, p: &Progress) {
    put!(out, p.sequence, p.at);
    for entry in [&p.spot, &p.linear] {
        let Some(row) = entry else {
            out.push(0);
            continue;
        };
        out.push(1);
        let used = &row.consumption;
        put!(out, used.sequence, used.at);
        text(out, &used.attempt_id);
        if let Some(a) = &row.acceptance {
            out.push(1);
            put!(out, a.sequence, a.at);
            text(out, &a.reference);
        } else {
            out.push(0)
        }
    }
}

// Keep unconsumed R9A records byte-identical. A subsequent freeze binds both legs.
pub(super) fn package(r: &Request, row: &Record, p: &Progress) -> (Vec<u8>, Vec<u8>) {
    let (c, mut receipt) = wire::encode(r, row);
    if p.used() {
        progress(&mut receipt, p)
    }
    (c, receipt)
}

pub(super) fn encode(a: &Approval, step: &Step, p: &Progress) -> (Vec<u8>, Vec<u8>) {
    let mut c = TAG.to_vec();
    put!(c, step.at);
    c.push(match step.role {
        Role::Spot => 1,
        Role::Linear => 2,
    });
    text(&mut c, &step.attempt);
    if let Some(s) = &step.proof {
        c.push(1);
        text(&mut c, s)
    } else {
        c.push(0)
    }
    // Bind the original request, both instructions, issuance time and hold.
    c.extend(wire::encode(a.request(), a.reservation()).1);
    let mut receipt = c.clone();
    progress(&mut receipt, p);
    (c, receipt)
}

// Replay reconstructs the entire suffix and compares every byte before publication.
pub(super) fn decode(c: &[u8]) -> Result<Step> {
    let mut s = c.strip_prefix(TAG).ok_or(Error::InvalidRecord)?;
    let at = u64::from_le_bytes(take(&mut s)?);
    let role = match take(&mut s)? {
        [1] => Role::Spot,
        [2] => Role::Linear,
        _ => return Err(Error::InvalidRecord),
    };
    let attempt = string(&mut s)?;
    let proof = match take(&mut s)? {
        [0] => None,
        [1] => Some(string(&mut s)?),
        _ => return Err(Error::InvalidRecord),
    };
    Ok(Step {
        at,
        role,
        attempt,
        proof,
    })
}

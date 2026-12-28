use super::super::codec::{put, string, take, text};
use super::{
    EndKind, Error, HedgeAck, HedgeHistory, HedgeRecord, HedgeUse, LegEnd, PairFill, Result, State,
    execution::Step, hedge_wire,
};

pub(super) fn command(s: &State, h: &HedgeRecord, u: &HedgeUse, step: &Step, ns: u64) -> Vec<u8> {
    let mut b = b"R10X".to_vec();
    put!(b, ns);
    match step {
        Step::Ack(a) => {
            b.push(1);
            put!(b, a.order_id);
            text(&mut b, &a.reference)
        }
        Step::Fill(f) => {
            b.push(2);
            b.push(f.taker.into());
            put!(
                b,
                f.order_id,
                f.match_id,
                f.qty,
                f.ticks,
                f.leaves,
                f.timestamp_ns
            );
        }
        Step::End(v) => {
            b.push(3);
            b.push(v.kind as u8);
            put!(b, v.use_sequence, v.order_id, v.cancelled, v.at_ns);
            b.extend(v.digest);
        }
    }
    put!(b, u.sequence);
    if let Some(a) = &s.execution.ack {
        text(&mut b, &a.reference)
    }
    if let Some(r) = &s.closed {
        for e in r.ends {
            b.extend(e.digest)
        }
    }
    b.extend(hedge_wire::encode(h, &s.progress).1);
    b
}

pub(super) fn receipt(mut b: Vec<u8>, e: &HedgeHistory, seq: u64) -> Vec<u8> {
    let x = e.leg;
    put!(
        b,
        seq,
        x.filled,
        x.remaining,
        x.signed_base_atoms,
        x.quote_atoms
    );
    if let Some(r) = &e.receipt {
        put!(
            b,
            r.original_sequence,
            r.net_base_atoms,
            r.gross_usd_atoms,
            r.position_lots,
            r.contracts
        );
    }
    b
}

pub(super) fn decode(c: &[u8]) -> Result<(Step, u64)> {
    let mut b = c.strip_prefix(b"R10X").ok_or(Error::InvalidRecord)?;
    let ns = u64::from_le_bytes(take(&mut b)?);
    let ty = take(&mut b)?;
    let mut num = || take(&mut b).map(u64::from_le_bytes);
    let step = match ty {
        [1] => Step::Ack(HedgeAck {
            order_id: num()?,
            reference: string(&mut b)?,
        }),
        [2] => {
            let [t] = take(&mut b)?;
            let mut n = || take(&mut b).map(u64::from_le_bytes);
            Step::Fill(PairFill {
                taker: t == 1,
                order_id: n()?,
                match_id: n()?,
                qty: n()?,
                ticks: n()?,
                leaves: n()?,
                timestamp_ns: n()?,
            })
        }
        [3] => {
            let kind = match take(&mut b)? {
                [1] => EndKind::Rejected,
                [2] => EndKind::Filled,
                [3] => EndKind::Cancelled,
                [4] => EndKind::Disconnected,
                _ => return Err(Error::InvalidRecord),
            };
            let mut n = || take(&mut b).map(u64::from_le_bytes);
            Step::End(LegEnd {
                kind,
                use_sequence: n()?,
                order_id: n()?,
                cancelled: n()?,
                at_ns: n()?,
                digest: take(&mut b)?,
            })
        }
        _ => return Err(Error::InvalidRecord),
    };
    Ok((step, ns))
}

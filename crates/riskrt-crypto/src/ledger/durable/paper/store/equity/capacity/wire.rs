use super::{Event, Fault, History, Limits, Result, Row, Scale, State, Stream};

macro_rules! put{
($v:ident,$($x:expr),+)=>{$($v.extend_from_slice(&($x).to_le_bytes());)+};
}

pub(super) fn header(h: &History, l: Limits) -> Result<Vec<u8>> {
    let s = &h.last.as_ref().ok_or(Fault::Anchor)?.0;
    let w = &s.w;
    let q = &s.q;
    if !s.order.is_empty() || w.held != 0 || w.btc_e8 != 0 {
        return Err(Fault::Anchor);
    }
    let mut b = h.p.header().map_err(|_| Fault::Anchor)?;
    let k = match l.scale {
        Scale::Full => 4u8,
        Scale::ThreeQuarters => 3,
        Scale::Half => 2,
        Scale::Quarter => 1,
        Scale::Frozen => 0,
    };
    put!(
        b,
        l.bps,
        k,
        w.number,
        w.cut.ledger,
        w.cut.journal,
        w.observed_ns,
        w.cash,
        q.publication,
        q.sequence,
        q.received,
        q.exchange,
        q.book,
        q.now,
        q.until,
        q.cents,
        q.size_e8
    );
    Ok(b)
}
pub(super) fn files(h: &History, l: Limits, new: bool) -> Result<[Stream; 2]> {
    let b = header(h, l)?;
    let [a, c] = &h.risk_files;
    Ok([
        Stream::open(a.clone(), b"R12CP001", &b, new, true)?,
        Stream::open(c.clone(), b"R12CK001", &b, new, true)?,
    ])
}

pub(super) fn event(r: Row) -> Vec<u8> {
    use Event::*;
    let mut b = Vec::new();
    put!(b, r.sequence, r.order);
    match r.event {
        Reserve(x) => {
            let [buy, sell] = x.fees_bps.unwrap_or_default();
            put!(
                b,
                1u8,
                x.lots,
                x.entry_cents,
                x.stop_cents,
                x.slip_cents,
                x.target_cents,
                u8::from(x.fees_bps.is_some()),
                buy,
                sell
            );
        }
        Fill {
            leg,
            execution,
            cash,
            lots,
        } => {
            put!(b, 2u8, leg as u8, execution, cash, lots);
        }
        CancelRequested => b.push(3),
        Cancelled { remaining } => {
            put!(b, 4u8, remaining);
        }
        Protection {
            after_fill,
            stop,
            target,
        } => {
            put!(b, 5u8, after_fill, stop, target);
        }
    }
    b
}
pub(super) fn encode(r: Row, s: State) -> Vec<u8> {
    let mut b = event(r);
    let (p, o, c) = s.charges();
    put!(
        b,
        s.order,
        s.pending,
        s.open,
        s.covered,
        u8::from(s.cancelling),
        u8::from(s.frozen),
        s.cap,
        s.last_fill,
        s.loss,
        s.debit,
        p,
        o,
        c
    );
    b
}

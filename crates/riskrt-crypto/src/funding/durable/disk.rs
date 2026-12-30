use super::{Failure, MAX_FUNDING_EVENTS, Movement, Payment, Result, Totals};
use crate::ledger::durable::reservations::stream::{self, Stream};
use std::path::Path;

// Eight rows of two u64s, two bounded IDs and an i128 fit a 4096-byte frame.
const CHUNK: usize = 8;
pub(super) struct Pair(Stream, Stream);
pub(super) fn summary(n: usize, t: Totals) -> String {
    format!(
        "{} {} {} {} {} {}",
        n, t.count, t.through, t.debit, t.credit, t.net
    )
}
fn encode(rows: &[Movement]) -> String {
    let mut text = String::new();
    for r in rows {
        let p = &r.payment;
        text.push_str(&format!(
            "{} {} {} {} {}\n",
            p.start, p.end, p.id, r.id, p.usd_atoms
        ));
    }
    text
}

impl Pair {
    pub fn open(a: &Path, b: &Path, header: &[u8], create: bool) -> Result<Self> {
        let a = stream::target(a, create)?;
        let b = stream::target(b, create)?;
        if a.starts_with(&b) || b.starts_with(&a) {
            return Err(Failure::Diverged);
        }
        if create {
            stream::initialize(&a)?;
            stream::initialize(&b)?
        }
        Ok(Self(
            Stream::open(a.join("events.bin"), b"R11FE001", header, create, true)?,
            Stream::open(b.join("retained.bin"), b"R11FK001", header, create, true)?,
        ))
    }
    pub fn check(&self, sync: bool) -> Result<()> {
        self.0.check(sync)?;
        self.1.check(sync)?;
        Ok(())
    }
    pub fn append(&mut self, rows: &[Movement], t: Totals) -> Result<()> {
        let head = summary(rows.len(), t);
        for stream in [&mut self.0, &mut self.1] {
            stream.append(b'S', head.as_bytes())?;
            for chunk in rows.chunks(CHUNK) {
                stream.append(b'E', encode(chunk).as_bytes())?
            }
        }
        self.check(false)
    }
    fn read(&mut self, tag: u8) -> Result<Option<String>> {
        let a = self.0.read(tag)?;
        if a != self.1.read(tag)? {
            return Err(Failure::Diverged);
        }
        a.map(String::from_utf8)
            .transpose()
            .map_err(|_| Failure::Diverged)
    }
    pub fn next(&mut self) -> Result<Option<(String, Vec<Movement>)>> {
        let Some(head) = self.read(b'S')? else {
            return Ok(None);
        };
        let bad = || Failure::Diverged;
        let n = head
            .split_once(' ')
            .ok_or_else(bad)?
            .0
            .parse::<usize>()
            .map_err(|_| bad())?;
        if !(1..=MAX_FUNDING_EVENTS).contains(&n) {
            return Err(bad());
        }
        let mut rows = Vec::with_capacity(n);
        while rows.len() < n {
            let block = self.read(b'E')?.ok_or_else(bad)?;
            let start = rows.len();
            let size = CHUNK.min(n - start);
            for line in block.lines() {
                if rows.len() - start >= size {
                    return Err(bad());
                }
                let mut f = line.split(' ');
                let mut field = || f.next().ok_or_else(bad);
                let start = field()?.parse().map_err(|_| bad())?;
                let end = field()?.parse().map_err(|_| bad())?;
                let id = field()?.into();
                let reference = field()?.into();
                let usd_atoms = field()?.parse().map_err(|_| bad())?;
                rows.push(Movement {
                    id: reference,
                    payment: Payment {
                        start,
                        end,
                        id,
                        usd_atoms,
                    },
                });
            }
            if rows.len() - start != size || encode(&rows[start..]) != block {
                return Err(bad());
            }
        }
        Ok(Some((head, rows)))
    }
}

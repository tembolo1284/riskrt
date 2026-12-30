//! One irreversible stop per signed paper history.
use super::{Failure, Result, Totals, disk};
use crate::ledger::durable::reservations::stream::Stream;
use std::path::Path;

pub(super) struct Guard {
    primary: Stream,
    copy: Stream,
    stopped: bool,
}

fn record(t: Totals, id: [u8; 128]) -> Vec<u8> {
    let mut data = id.to_vec();
    data.extend_from_slice(disk::summary(0, t).as_bytes());
    data
}

impl Guard {
    pub fn open(
        a: &Path,
        b: &Path,
        header: &[u8],
        create: bool,
        t: Totals,
        expected: Option<[u8; 128]>,
    ) -> Result<Self> {
        let mut primary = Stream::open(a.join("review.bin"), b"R11RP001", header, create, true)?;
        let mut copy = Stream::open(b.join("review.bin"), b"R11RC001", header, create, true)?;
        let row = primary.read(b'R')?;
        if row != copy.read(b'R')? || primary.read(b'R')?.is_some() || copy.read(b'R')?.is_some() {
            return Err(Failure::Diverged);
        }
        primary.check(true)?;
        copy.check(true)?;
        match (row, expected) {
            (None, None) => (),
            (None, Some(_)) => return Err(Failure::Rollback),
            (Some(_), None) => return Err(Failure::Suspended),
            (Some(r), Some(id)) if r == record(t, id) => (),
            _ => return Err(Failure::Diverged),
        }
        Ok(Self {
            primary,
            copy,
            stopped: expected.is_some(),
        })
    }
    pub fn check(&self) -> Result<()> {
        self.primary.check(false)?;
        self.copy.check(false)?;
        Ok(())
    }
    pub fn stopped(&self) -> bool {
        self.stopped
    }
    pub fn stop(&mut self, t: Totals, id: [u8; 128]) -> Result<()> {
        let data = record(t, id);
        self.primary.append(b'R', &data)?;
        self.copy.append(b'R', &data)?;
        self.check()?;
        self.stopped = true;
        Ok(())
    }
}

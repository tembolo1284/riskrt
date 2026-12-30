//! One irreversible stop per signed paper history.
use super::{Failure, Result, Totals, disk};
use crate::ledger::durable::reservations::stream::Stream;
use std::path::Path;

pub(super) struct Guard {
    primary: Stream,
    copy: Stream,
    stopped: bool,
    policy: Option<super::ReviewPolicy>,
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
        policy: Option<super::ReviewPolicy>,
    ) -> Result<Self> {
        let mut primary = Stream::open(a.join("review.bin"), b"R11RP001", header, create, true)?;
        let mut copy = Stream::open(b.join("review.bin"), b"R11RC001", header, create, true)?;
        let row = primary.read(b'R')?;
        if row != copy.read(b'R')? {
            return Err(Failure::Diverged);
        }
        let seal = policy.as_ref().and_then(|p| p.decision);
        let bytes = seal.as_ref().map(|v| v.as_slice());
        if (seal.is_some() && expected.is_none())
            || primary.read(b'D')?.as_deref() != bytes
            || copy.read(b'D')?.as_deref() != bytes
            || primary.read(b'D')?.is_some()
            || copy.read(b'D')?.is_some()
        {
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
            policy,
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
    pub fn decide(&mut self, seal: [u8; 80]) -> Result<bool> {
        let p = self.policy.as_mut().ok_or(Failure::Diverged)?;
        if let Some(old) = p.decision {
            return if old == seal {
                Ok(false)
            } else {
                Err(Failure::Diverged)
            };
        }
        self.primary.append(b'D', &seal)?;
        self.copy.append(b'D', &seal)?;
        p.decision = Some(seal);
        self.check()?;
        Ok(true)
    }
}

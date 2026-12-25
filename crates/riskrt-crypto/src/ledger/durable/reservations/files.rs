use super::{
    Checkpoint, Error, Result, checkpoint, codec,
    stream::{self, Stream},
};
use crate::collateral::Record;
use std::path::Path;

pub(super) struct Files {
    commands: Stream,
    receipts: Stream,
    retained: Option<Stream>,
}

pub(super) enum Domain<'a> {
    Pools(Option<&'a Checkpoint>),
    Packages(&'a Checkpoint),
}
impl Files {
    pub fn open(
        path: &Path,
        header: &[u8],
        create: bool,
        write: bool,
        domain: Domain<'_>,
    ) -> Result<Self> {
        let cp = match domain {
            Domain::Pools(c) => c,
            Domain::Packages(c) => Some(c),
        };
        let root = stream::target(path, create)?;
        let other = cp
            .map(|c| stream::target(&c.directory, create))
            .transpose()?;
        if other
            .as_ref()
            .is_some_and(|p| p.starts_with(&root) || root.starts_with(p))
        {
            return Err(Error::UnsafePath);
        }
        if create {
            stream::initialize(&root)?;
            if let Some(p) = &other {
                stream::initialize(p)?;
            }
        }
        // v2 cannot be opened with a v1 writer, even if retention disappears.
        let (a, b) = if matches!(domain, Domain::Packages(_)) {
            (b"R9AC0001", b"R9AR0001")
        } else if cp.is_some() {
            (b"R8BC0002", b"R8BR0002")
        } else {
            (b"R8BC0001", b"R8BR0001")
        };
        let commands = Stream::open(root.join("commands.bin"), a, header, create, write)?;
        let receipts = Stream::open(root.join("receipts.bin"), b, header, create, write)?;
        let retained = other
            .map(|p| match domain {
                Domain::Packages(_) => super::packages::retained(&p, header, create, write),
                Domain::Pools(_) => checkpoint::open(&p, header, create, write),
            })
            .transpose()?;
        Ok(Self {
            commands,
            receipts,
            retained,
        })
    }

    pub fn check(&self, resync: bool) -> Result<()> {
        self.commands.check(resync)?;
        self.receipts.check(resync)?;
        if let Some(k) = &self.retained {
            k.check(resync)?;
        }
        Ok(())
    }

    pub fn next(&mut self) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        let pair = match (self.commands.read(b'C')?, self.receipts.read(b'R')?) {
            (None, None) => None,
            (Some(c), Some(r)) => Some((c, r)),
            _ => return Err(Error::Diverged),
        };
        if let Some(k) = &mut self.retained {
            match (&pair, k.read(b'K')?) {
                (None, None) => {}
                (None, Some(_)) => return Err(Error::Rollback),
                (Some((c, r)), Some(data)) if checkpoint::encode(c, r)? == data => {}
                _ => return Err(Error::Diverged),
            }
        }
        Ok(pair)
    }

    pub fn append(&mut self, row: &Record) -> Result<()> {
        let command = codec::command(&row.event);
        let mut receipt = command.clone();
        codec::balances(&mut receipt, &row.after);
        self.append_encoded(&command, &receipt)
    }
    pub fn append_encoded(&mut self, command: &[u8], receipt: &[u8]) -> Result<()> {
        self.commands.append(b'C', command)?;
        self.receipts.append(b'R', receipt)?;
        if let Some(k) = &mut self.retained {
            k.append(b'K', &checkpoint::encode(command, receipt)?)?;
        }
        self.check(false)
    }
}

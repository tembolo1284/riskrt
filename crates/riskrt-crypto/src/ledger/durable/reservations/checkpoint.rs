//! Independent, append-only receipt history for a paper reservation book.
use super::{
    Error, Result, Store, prepare, replay,
    stream::{self, Stream},
};
use crate::collateral::{Opening, View};
use std::path::{Path, PathBuf};

/// Use a separate trusted retention location and a unique nonzero history ID.
/// Retain the ID and opening outside the primary book. Never reuse an ID.
#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub(super) directory: PathBuf,
    pub(super) history: u128,
    pub(super) hedge_bps: Option<u32>,
    pub(super) limits: Option<super::packages::ExposureLimits>,
    pub(super) package_pin: Option<[u8; 32]>,
}

impl Checkpoint {
    pub fn new(directory: impl AsRef<Path>, history: u128) -> Result<Self> {
        if history == 0 {
            return Err(Error::Binding);
        }
        Ok(Self {
            directory: std::path::absolute(directory)?,
            history,
            hedge_bps: None,
            limits: None,
            package_pin: None,
        })
    }

    /// Both directories must be fresh and have existing, trusted parents.
    pub fn create(
        &self,
        primary: impl AsRef<Path>,
        opening: Opening,
        capacity: usize,
    ) -> Result<Store> {
        Store::load(
            primary.as_ref(),
            opening,
            capacity,
            0,
            true,
            true,
            Some(self),
        )
    }

    /// Replay all three streams. No trimming, regeneration or automatic retry.
    pub fn recover(
        &self,
        primary: impl AsRef<Path>,
        opening: Opening,
        capacity: usize,
        minimum: u64,
    ) -> Result<Store> {
        Store::load(
            primary.as_ref(),
            opening,
            capacity,
            minimum,
            false,
            true,
            Some(self),
        )
    }

    /// Compare a stopped primary book or a staged backup under shared locks.
    pub fn inspect(
        &self,
        primary: impl AsRef<Path>,
        opening: Opening,
        capacity: usize,
        minimum: u64,
    ) -> Result<View> {
        let store = Store::load(
            primary.as_ref(),
            opening,
            capacity,
            minimum,
            false,
            false,
            Some(self),
        )?;
        Ok(store.view()?.clone())
    }

    /// Diagnostic only. A retained prefix cannot authorize spending or release.
    pub fn retained_sequence(&self, opening: &Opening, capacity: usize) -> Result<u64> {
        let (mut book, header) = prepare(opening, capacity, Some(self))?;
        let root = stream::target(&self.directory, false)?;
        let mut log = open(&root, &header, false, false)?;
        while let Some(row) = log.read(b'K')? {
            let (size, receipt) = row.split_first_chunk::<4>().ok_or(Error::InvalidRecord)?;
            let command = receipt
                .get(..u32::from_le_bytes(*size) as usize)
                .ok_or(Error::InvalidRecord)?;
            replay(&mut book, opening, command, receipt)?;
        }
        log.check(false)?;
        Ok(book.view().sequence)
    }
}

pub(super) fn open(root: &Path, header: &[u8], create: bool, write: bool) -> Result<Stream> {
    Stream::open(
        root.join("checkpoints.bin"),
        b"R8BK0001",
        header,
        create,
        write,
    )
}

// The canonical receipt starts with the complete command. Record its boundary
// so a reader can validate this stream without either primary journal.
pub(super) fn encode(command: &[u8], receipt: &[u8]) -> Result<Vec<u8>> {
    let len = u32::try_from(command.len()).map_err(|_| Error::InvalidRecord)?;
    let mut data = len.to_le_bytes().to_vec();
    data.extend_from_slice(receipt);
    Ok(data)
}

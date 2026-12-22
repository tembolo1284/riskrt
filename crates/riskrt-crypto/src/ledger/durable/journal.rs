//! Append-only paper portfolio journal.
//!
//! Exclusive writer ownership is maintained for the lifetime
//! of the journal handle. Read-only inspection uses a shared
//! lock.
//!
//! Any failed append poisons the writer. Recovery is required
//! before further accounting mutations may be attempted.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::Path;

use super::codec::{decode_record, encode_record};

use super::event::{LedgerEvent, LedgerRecord};

use super::frame::{encode_frame, frame_size, read_exact, read_frame};

use super::{DurableLedgerError as Error, LEDGER_JOURNAL_MAGIC};

type Result<T> = std::result::Result<T, Error>;

fn acquire_lock(file: &File, writable: bool) -> Result<()> {
    let result = if writable {
        File::try_lock(file)
    } else {
        File::try_lock_shared(file)
    };

    match result {
        Ok(()) => Ok(()),

        Err(TryLockError::WouldBlock) => Err(Error::LockBusy),

        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    File::open(parent)?.sync_all()?;

    Ok(())
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> Result<()> {
    Err(Error::UnsupportedPlatform)
}

#[derive(Debug)]
pub(super) struct LedgerJournal {
    file: File,

    next_sequence: u64,

    end_offset: u64,

    writable: bool,

    ready: bool,

    poisoned: bool,
}

impl LedgerJournal {
    pub(super) fn create(path: &Path) -> Result<Self> {
        if !cfg!(unix) {
            return Err(Error::UnsupportedPlatform);
        }

        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .open(path)?;

        acquire_lock(&file, true)?;

        file.write_all(LEDGER_JOURNAL_MAGIC)?;

        file.sync_all()?;

        sync_parent(path)?;

        Ok(Self {
            file,
            next_sequence: 1,
            end_offset: LEDGER_JOURNAL_MAGIC.len() as u64,
            writable: true,
            ready: true,
            poisoned: false,
        })
    }

    pub(super) fn open(path: &Path, writable: bool) -> Result<Self> {
        if writable && !cfg!(unix) {
            return Err(Error::UnsupportedPlatform);
        }

        let mut file = OpenOptions::new().read(true).append(writable).open(path)?;

        acquire_lock(&file, writable)?;

        let mut magic = [0_u8; 8];

        read_exact(&mut file, &mut magic)?;

        if &magic != LEDGER_JOURNAL_MAGIC {
            return Err(Error::BadMagic);
        }

        Ok(Self {
            file,
            next_sequence: 1,
            end_offset: LEDGER_JOURNAL_MAGIC.len() as u64,
            writable,
            ready: false,
            poisoned: false,
        })
    }

    pub(super) fn last_sequence(&self) -> u64 {
        self.next_sequence - 1
    }

    pub(super) fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    pub(super) fn poison(&mut self) {
        self.poisoned = true;
    }

    pub(super) fn read_next(&mut self) -> Result<Option<LedgerRecord>> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }

        if self.ready {
            return Ok(None);
        }

        let Some(payload) = read_frame(&mut self.file)? else {
            if self.file.metadata()?.len() != self.end_offset {
                return Err(Error::ExternalModification);
            }

            self.ready = true;

            return Ok(None);
        };

        let record = decode_record(&payload)?;

        if record.sequence != self.next_sequence {
            return Err(Error::SequenceMismatch {
                expected: self.next_sequence,
                actual: record.sequence,
            });
        }

        let next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or(Error::ArithmeticOverflow)?;

        let end_offset = self
            .end_offset
            .checked_add(frame_size(payload.len())?)
            .ok_or(Error::ArithmeticOverflow)?;

        self.next_sequence = next_sequence;

        self.end_offset = end_offset;

        Ok(Some(record))
    }

    pub(super) fn append(&mut self, event: LedgerEvent) -> Result<u64> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }

        if !self.writable {
            return Err(Error::ReadOnly);
        }

        if !self.ready {
            return Err(Error::NotReady);
        }

        let result = self.append_checked(event);

        if result.is_err() {
            self.poison();
        }

        result
    }

    fn append_checked(&mut self, event: LedgerEvent) -> Result<u64> {
        if self.file.metadata()?.len() != self.end_offset {
            return Err(Error::ExternalModification);
        }

        let sequence = self.next_sequence;

        let next_sequence = sequence.checked_add(1).ok_or(Error::ArithmeticOverflow)?;

        let record = LedgerRecord { sequence, event };

        let payload = encode_record(&record)?;

        let frame = encode_frame(&payload)?;

        let end_offset = self
            .end_offset
            .checked_add(frame_size(payload.len())?)
            .ok_or(Error::ArithmeticOverflow)?;

        self.file.write_all(&frame)?;

        // This is the durable commit boundary.
        self.file.sync_all()?;

        if self.file.metadata()?.len() != end_offset {
            return Err(Error::ExternalModification);
        }

        self.next_sequence = next_sequence;

        self.end_offset = end_offset;

        Ok(sequence)
    }
}

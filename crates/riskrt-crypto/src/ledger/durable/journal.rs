//! Shared durable journal infrastructure.
//!
//! FrameJournal owns physical framing, synchronization,
//! sequence enforcement, and filesystem ownership.
//!
//! LedgerJournal retains the existing portfolio journal
//! format and typed record interface.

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
pub(super) struct FrameJournal {
    file: File,

    next_sequence: u64,

    end_offset: u64,

    writable: bool,

    ready: bool,

    poisoned: bool,
}

impl FrameJournal {
    pub(super) fn create(path: &Path, magic: &[u8; 8]) -> Result<Self> {
        if !cfg!(unix) {
            return Err(Error::UnsupportedPlatform);
        }

        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .open(path)?;

        acquire_lock(&file, true)?;

        file.write_all(magic)?;

        file.sync_all()?;

        sync_parent(path)?;

        Ok(Self {
            file,
            next_sequence: 1,
            end_offset: magic.len() as u64,
            writable: true,
            ready: true,
            poisoned: false,
        })
    }

    pub(super) fn open(path: &Path, writable: bool, expected_magic: &[u8; 8]) -> Result<Self> {
        if writable && !cfg!(unix) {
            return Err(Error::UnsupportedPlatform);
        }

        let mut file = OpenOptions::new().read(true).append(writable).open(path)?;

        acquire_lock(&file, writable)?;

        let mut magic = [0_u8; 8];

        read_exact(&mut file, &mut magic)?;

        if &magic != expected_magic {
            return Err(Error::BadMagic);
        }

        Ok(Self {
            file,
            next_sequence: 1,
            end_offset: magic.len() as u64,
            writable,
            ready: false,
            poisoned: false,
        })
    }

    pub(super) fn next_sequence(&self) -> u64 {
        self.next_sequence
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

    /// Check the locked descriptor against its named path before use.
    #[cfg(unix)]
    pub(super) fn verify_path(&self, path: &Path, resync: bool) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let a = self.file.metadata()?;
        let b = std::fs::symlink_metadata(path)?;
        if !b.is_file()
            || a.nlink() != 1
            || (a.dev(), a.ino()) != (b.dev(), b.ino())
            || a.len() != self.end_offset
        {
            return Err(Error::ExternalModification);
        }
        if self.writable && resync {
            self.file.sync_all()?;
        }
        Ok(())
    }

    fn payload_sequence(payload: &[u8]) -> Result<u64> {
        let bytes: [u8; 8] = payload
            .get(..8)
            .ok_or(Error::InvalidEncoding)?
            .try_into()
            .map_err(|_| Error::InvalidEncoding)?;

        Ok(u64::from_le_bytes(bytes))
    }

    fn validate_sequence(&self, payload: &[u8]) -> Result<()> {
        let actual = Self::payload_sequence(payload)?;

        if actual != self.next_sequence {
            return Err(Error::SequenceMismatch {
                expected: self.next_sequence,
                actual,
            });
        }

        Ok(())
    }

    pub(super) fn read_next(&mut self) -> Result<Option<Vec<u8>>> {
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

        self.validate_sequence(&payload)?;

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

        Ok(Some(payload))
    }

    pub(super) fn append(&mut self, payload: &[u8]) -> Result<u64> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }

        if !self.writable {
            return Err(Error::ReadOnly);
        }

        if !self.ready {
            return Err(Error::NotReady);
        }

        let result = self.append_checked(payload);

        if result.is_err() {
            self.poison();
        }

        result
    }

    fn append_checked(&mut self, payload: &[u8]) -> Result<u64> {
        if self.file.metadata()?.len() != self.end_offset {
            return Err(Error::ExternalModification);
        }

        self.validate_sequence(payload)?;

        let sequence = self.next_sequence;

        let next_sequence = sequence.checked_add(1).ok_or(Error::ArithmeticOverflow)?;

        let frame = encode_frame(payload)?;

        let end_offset = self
            .end_offset
            .checked_add(frame_size(payload.len())?)
            .ok_or(Error::ArithmeticOverflow)?;

        self.file.write_all(&frame)?;

        self.file.sync_all()?;

        if self.file.metadata()?.len() != end_offset {
            return Err(Error::ExternalModification);
        }

        self.next_sequence = next_sequence;

        self.end_offset = end_offset;

        Ok(sequence)
    }
}

/// Existing typed portfolio journal.
///
/// Its original magic, encoding, and public behavior are
/// retained.
#[derive(Debug)]
pub(super) struct LedgerJournal {
    raw: FrameJournal,
}

impl LedgerJournal {
    pub(super) fn create(path: &Path) -> Result<Self> {
        Ok(Self {
            raw: FrameJournal::create(path, LEDGER_JOURNAL_MAGIC)?,
        })
    }

    pub(super) fn open(path: &Path, writable: bool) -> Result<Self> {
        Ok(Self {
            raw: FrameJournal::open(path, writable, LEDGER_JOURNAL_MAGIC)?,
        })
    }

    pub(super) fn last_sequence(&self) -> u64 {
        self.raw.last_sequence()
    }

    pub(super) fn is_poisoned(&self) -> bool {
        self.raw.is_poisoned()
    }

    pub(super) fn poison(&mut self) {
        self.raw.poison();
    }

    pub(super) fn read_next(&mut self) -> Result<Option<LedgerRecord>> {
        self.raw
            .read_next()?
            .map(|payload| decode_record(&payload))
            .transpose()
    }

    pub(super) fn append(&mut self, event: LedgerEvent) -> Result<u64> {
        if self.raw.is_poisoned() {
            return Err(Error::Poisoned);
        }

        let record = LedgerRecord {
            sequence: self.raw.next_sequence(),
            event,
        };

        let payload = match encode_record(&record) {
            Ok(payload) => payload,

            Err(error) => {
                self.raw.poison();

                return Err(error);
            }
        };

        self.raw.append(&payload)
    }
}

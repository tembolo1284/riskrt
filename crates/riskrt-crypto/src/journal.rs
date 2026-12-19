//! Durable append-only crypto risk journal.
//!
//! File format:
//! - Eight-byte magic.
//! - Length-prefixed record payloads.
//! - CRC32 checksum per payload.
//!
//! Append success requires sync_all success.
//! Incomplete trailing frames are rejected.
//!
//! Writers acquire an exclusive operating-system file lock.
//! Inspectors acquire a shared operating-system file lock.
//!
//! Locks remain held for the lifetime of the file handle.
//! Lock acquisition is nonblocking and fails closed.
//!
//! The journal directory must be trusted. Journal files
//! must not be renamed, replaced or removed while in use.

use std::fmt;

use std::fs::{File, OpenOptions, TryLockError};

use std::io::{self, Read, Write};

use std::path::Path;

use crate::codec::{CodecError, MAX_PAYLOAD_BYTES, decode_record, encode_record};

use crate::event::{RiskEvent, RiskRecord};

pub const JOURNAL_MAGIC: &[u8; 8] = b"RRTJ0001";

#[derive(Debug)]
pub enum JournalError {
    Io(io::Error),

    Codec(CodecError),

    LockBusy,

    BadMagic,

    BadChecksum,

    InvalidLength,

    TruncatedFrame,

    SequenceMismatch { expected: u64, actual: u64 },

    ArithmeticOverflow,

    ExternalModification,

    NotReady,

    ReadOnly,

    Poisoned,
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => {
                write!(f, "journal I/O error: {error}")
            }

            Self::Codec(error) => {
                write!(f, "journal codec error: {error}")
            }

            Self::LockBusy => f.write_str("journal is locked by another owner"),

            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for JournalError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),

            Self::Codec(error) => Some(error),

            _ => None,
        }
    }
}

impl From<io::Error> for JournalError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<CodecError> for JournalError {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

impl From<TryLockError> for JournalError {
    fn from(value: TryLockError) -> Self {
        match value {
            TryLockError::WouldBlock => Self::LockBusy,

            TryLockError::Error(error) => Self::Io(error),
        }
    }
}

/// Establish journal ownership before reading or writing
/// any application-level journal contents.
///
/// The lock is retained by the file handle itself.
fn acquire_lock(file: &File, writable: bool) -> Result<(), JournalError> {
    if writable {
        file.try_lock()?;
    } else {
        file.try_lock_shared()?;
    }

    Ok(())
}

/// Standard reflected IEEE CRC32.
///
/// Detects accidental corruption, not malicious tampering.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;

    for byte in bytes {
        crc ^= u32::from(*byte);

        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();

            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }

    !crc
}

fn read_exact_frame(file: &mut File, bytes: &mut [u8]) -> Result<(), JournalError> {
    match file.read_exact(bytes) {
        Ok(()) => Ok(()),

        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            Err(JournalError::TruncatedFrame)
        }

        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<(), JournalError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    File::open(parent)?.sync_all()?;

    Ok(())
}

/// Directory-entry durability requires additional
/// platform-specific work on non-Unix systems.
#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> Result<(), JournalError> {
    Ok(())
}

#[derive(Debug)]
pub(crate) struct Journal {
    file: File,

    next_sequence: u64,

    end_offset: u64,

    ready: bool,

    writable: bool,

    poisoned: bool,
}

impl Journal {
    pub(crate) fn create(path: &Path) -> Result<Self, JournalError> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .open(path)?;

        // Establish exclusive ownership before initializing
        // the journal contents.

        acquire_lock(&file, true)?;

        file.write_all(JOURNAL_MAGIC)?;

        file.sync_all()?;

        sync_parent(path)?;

        Ok(Self {
            file,

            next_sequence: 1,

            end_offset: JOURNAL_MAGIC.len() as u64,

            ready: true,

            writable: true,

            poisoned: false,
        })
    }

    pub(crate) fn open(path: &Path) -> Result<Self, JournalError> {
        Self::open_existing(path, true)
    }

    pub(crate) fn open_read_only(path: &Path) -> Result<Self, JournalError> {
        Self::open_existing(path, false)
    }

    fn open_existing(path: &Path, writable: bool) -> Result<Self, JournalError> {
        let mut file = OpenOptions::new().read(true).append(writable).open(path)?;

        // Ownership must be established before reading
        // the header or replaying any records.

        acquire_lock(&file, writable)?;

        let mut magic = [0_u8; 8];

        read_exact_frame(&mut file, &mut magic)?;

        if &magic != JOURNAL_MAGIC {
            return Err(JournalError::BadMagic);
        }

        Ok(Self {
            file,

            next_sequence: 1,

            end_offset: JOURNAL_MAGIC.len() as u64,

            ready: false,

            writable,

            poisoned: false,
        })
    }

    pub(crate) fn last_sequence(&self) -> u64 {
        self.next_sequence - 1
    }

    pub(crate) const fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    pub(crate) fn read_next(&mut self) -> Result<Option<RiskRecord>, JournalError> {
        if self.poisoned {
            return Err(JournalError::Poisoned);
        }

        if self.ready {
            return Ok(None);
        }

        let mut length_bytes = [0_u8; 4];

        let first = self.file.read(&mut length_bytes[..1])?;

        if first == 0 {
            if self.file.metadata()?.len() != self.end_offset {
                return Err(JournalError::ExternalModification);
            }

            self.ready = true;

            return Ok(None);
        }

        read_exact_frame(&mut self.file, &mut length_bytes[1..])?;

        let length = usize::try_from(u32::from_le_bytes(length_bytes))
            .map_err(|_| JournalError::InvalidLength)?;

        if length == 0 || length > MAX_PAYLOAD_BYTES {
            return Err(JournalError::InvalidLength);
        }

        let mut payload = vec![0_u8; length];

        read_exact_frame(&mut self.file, &mut payload)?;

        let mut checksum_bytes = [0_u8; 4];

        read_exact_frame(&mut self.file, &mut checksum_bytes)?;

        let expected_checksum = u32::from_le_bytes(checksum_bytes);

        if crc32(&payload) != expected_checksum {
            return Err(JournalError::BadChecksum);
        }

        let record = decode_record(&payload)?;

        if record.sequence != self.next_sequence {
            return Err(JournalError::SequenceMismatch {
                expected: self.next_sequence,

                actual: record.sequence,
            });
        }

        let next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or(JournalError::ArithmeticOverflow)?;

        let end_offset = self
            .end_offset
            .checked_add(length as u64 + 8)
            .ok_or(JournalError::ArithmeticOverflow)?;

        self.next_sequence = next_sequence;

        self.end_offset = end_offset;

        Ok(Some(record))
    }

    pub(crate) fn append(&mut self, event: RiskEvent) -> Result<u64, JournalError> {
        self.append_with(event, |file, frame| {
            file.write_all(frame)?;

            file.sync_all()?;

            Ok(())
        })
    }

    /// Shared append implementation.
    ///
    /// The production path writes and synchronizes the
    /// complete frame. Unit tests can inject failures.
    fn append_with<F>(&mut self, event: RiskEvent, write_frame: F) -> Result<u64, JournalError>
    where
        F: FnOnce(&mut File, &[u8]) -> io::Result<()>,
    {
        if self.poisoned {
            return Err(JournalError::Poisoned);
        }

        if !self.writable {
            return Err(JournalError::ReadOnly);
        }

        if !self.ready {
            return Err(JournalError::NotReady);
        }

        let sequence = self.next_sequence;

        let next_sequence = sequence
            .checked_add(1)
            .ok_or(JournalError::ArithmeticOverflow)?;

        let record = RiskRecord { sequence, event };

        let payload = encode_record(&record)?;

        let length = u32::try_from(payload.len()).map_err(|_| JournalError::InvalidLength)?;

        let checksum = crc32(&payload);

        let mut frame = Vec::with_capacity(payload.len() + 8);

        frame.extend_from_slice(&length.to_le_bytes());

        frame.extend_from_slice(&payload);

        frame.extend_from_slice(&checksum.to_le_bytes());

        let new_end_offset = self
            .end_offset
            .checked_add(frame.len() as u64)
            .ok_or(JournalError::ArithmeticOverflow)?;

        let result = (|| -> Result<(), JournalError> {
            // Preserve the existing external modification
            // defense, even with cooperating owners locked.

            if self.file.metadata()?.len() != self.end_offset {
                return Err(JournalError::ExternalModification);
            }

            write_frame(&mut self.file, &frame)?;

            Ok(())
        })();

        if let Err(error) = result {
            self.poisoned = true;

            return Err(error);
        }

        self.next_sequence = next_sequence;

        self.end_offset = new_end_offset;

        Ok(sequence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;

    use std::path::PathBuf;

    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            loop {
                let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);

                let directory = std::env::temp_dir()
                    .join(format!("riskrt-journal-unit-{}-{id}", std::process::id(),));

                match fs::create_dir(&directory) {
                    Ok(()) => return Self(directory),

                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        continue;
                    }

                    Err(error) => {
                        panic!("could not create directory: {error}");
                    }
                }
            }
        }

        fn path(&self) -> PathBuf {
            self.0.join("test.riskj")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn genesis() -> RiskEvent {
        RiskEvent::Opened {
            portfolio_id: "test-portfolio".to_owned(),

            capacity: 32,
        }
    }

    #[test]
    fn crc32_matches_standard_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn crc32_empty_payload() {
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn partial_write_failure_poisons_journal() {
        let scratch = Scratch::new();

        let path = scratch.path();

        let mut journal = Journal::create(&path).unwrap();

        let result = journal.append_with(genesis(), |file, frame| {
            file.write_all(&frame[..2])?;

            Err(io::Error::other("injected partial write failure"))
        });

        assert!(matches!(result, Err(JournalError::Io(_))));

        assert!(journal.is_poisoned());

        assert_eq!(journal.last_sequence(), 0);

        assert!(matches!(
            journal.append(genesis()),
            Err(JournalError::Poisoned)
        ));

        drop(journal);

        let mut recovered = Journal::open_read_only(&path).unwrap();

        assert!(matches!(
            recovered.read_next(),
            Err(JournalError::TruncatedFrame)
        ));
    }

    #[test]
    fn simulated_sync_failure_poisons_journal() {
        let scratch = Scratch::new();

        let path = scratch.path();

        let mut journal = Journal::create(&path).unwrap();

        let result = journal.append_with(genesis(), |file, frame| {
            file.write_all(frame)?;

            // Simulate failure after writing the full
            // frame but before successful sync.

            Err(io::Error::other("injected synchronization failure"))
        });

        assert!(matches!(result, Err(JournalError::Io(_))));

        assert!(journal.is_poisoned());

        assert_eq!(journal.last_sequence(), 0);

        assert!(matches!(
            journal.append(genesis()),
            Err(JournalError::Poisoned)
        ));

        drop(journal);

        // The complete frame remains readable in this
        // controlled test. An actual power failure could
        // produce a different result.

        let mut recovered = Journal::open_read_only(&path).unwrap();

        let record = recovered.read_next().unwrap().unwrap();

        assert_eq!(record.sequence, 1);

        assert_eq!(record.event, genesis());

        assert!(recovered.read_next().unwrap().is_none());
    }

    #[test]
    fn writer_blocks_second_journal_handle() {
        let scratch = Scratch::new();

        let path = scratch.path();

        let mut writer = Journal::create(&path).unwrap();

        writer.append(genesis()).unwrap();

        assert!(matches!(Journal::open(&path), Err(JournalError::LockBusy)));

        assert!(matches!(
            Journal::open_read_only(&path),
            Err(JournalError::LockBusy)
        ));

        drop(writer);

        let mut recovered = Journal::open(&path).unwrap();

        let record = recovered.read_next().unwrap().unwrap();

        assert_eq!(record.sequence, 1);

        assert_eq!(record.event, genesis());
    }
}

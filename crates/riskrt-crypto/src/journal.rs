//! Durable append-only crypto risk journal.
//!
//! File format:
//!
//! - Eight-byte journal magic.
//! - Repeated length-prefixed record payloads.
//! - CRC32 checksum per payload.
//!
//! Append success requires sync_all success.
//!
//! Recovery rejects incomplete trailing frames rather than
//! silently truncating potentially important execution events.
//!
//! Exclusive single-writer ownership must be established
//! externally. This module does not implement OS file locking.

use std::fs::{File, OpenOptions};

use std::io::{self, Read, Write};

use std::fmt;
use std::path::Path;

use crate::codec::{CodecError, MAX_PAYLOAD_BYTES, decode_record, encode_record};

use crate::event::{RiskEvent, RiskRecord};

pub const JOURNAL_MAGIC: &[u8; 8] = b"RRTJ0001";

#[derive(Debug)]
pub enum JournalError {
    Io(io::Error),

    Codec(CodecError),

    BadMagic,

    BadChecksum,

    InvalidLength,

    TruncatedFrame,

    SequenceMismatch { expected: u64, actual: u64 },

    ArithmeticOverflow,

    ExternalModification,

    NotReady,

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

/// Standard CRC32 using the reflected IEEE polynomial.
///
/// This is a corruption detection mechanism, not
/// cryptographic authentication.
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

/// Synchronize the directory entry on Unix systems after
/// creating a new journal.
#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<(), JournalError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    File::open(parent)?.sync_all()?;

    Ok(())
}

/// Non-Unix directory-entry durability requires
/// platform-specific implementation.
#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> Result<(), JournalError> {
    Ok(())
}

/// Internal low-level journal.
///
/// The higher-level replay module coordinates validation,
/// append and publication of registry state.
#[derive(Debug)]
pub(crate) struct Journal {
    file: File,

    next_sequence: u64,

    end_offset: u64,

    ready: bool,

    poisoned: bool,
}

impl Journal {
    /// Create a new file without overwriting an existing journal.
    pub(crate) fn create(path: &Path) -> Result<Self, JournalError> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .open(path)?;

        file.write_all(JOURNAL_MAGIC)?;

        file.sync_all()?;

        sync_parent(path)?;

        Ok(Self {
            file,

            next_sequence: 1,

            end_offset: JOURNAL_MAGIC.len() as u64,

            ready: true,

            poisoned: false,
        })
    }

    /// Open an existing journal for sequential replay.
    ///
    /// Appending remains disabled until the full journal
    /// has been successfully read.
    pub(crate) fn open(path: &Path) -> Result<Self, JournalError> {
        let mut file = OpenOptions::new().read(true).append(true).open(path)?;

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

            poisoned: false,
        })
    }

    pub(crate) fn last_sequence(&self) -> u64 {
        self.next_sequence - 1
    }

    pub(crate) const fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Read the next complete frame.
    ///
    /// None indicates clean end-of-file.
    pub(crate) fn read_next(&mut self) -> Result<Option<RiskRecord>, JournalError> {
        if self.poisoned {
            return Err(JournalError::Poisoned);
        }

        if self.ready {
            return Ok(None);
        }

        let mut length_bytes = [0_u8; 4];

        // A clean EOF before any part of a frame is valid.
        // EOF after a frame has begun is not valid.

        let first = self.file.read(&mut length_bytes[..1])?;

        if first == 0 {
            if self.file.metadata()?.len() != self.end_offset {
                return Err(JournalError::ExternalModification);
            }

            self.ready = true;

            return Ok(None);
        }

        read_exact_frame(&mut self.file, &mut length_bytes[1..])?;

        let length = u32::from_le_bytes(length_bytes);

        let length = usize::try_from(length).map_err(|_| JournalError::InvalidLength)?;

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

    /// Append a record and synchronize it to storage.
    ///
    /// An I/O failure during append poisons the journal.
    /// The caller must stop mutating state and perform recovery.
    pub(crate) fn append(&mut self, event: RiskEvent) -> Result<u64, JournalError> {
        if self.poisoned {
            return Err(JournalError::Poisoned);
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
            if self.file.metadata()?.len() != self.end_offset {
                return Err(JournalError::ExternalModification);
            }

            self.file.write_all(&frame)?;

            self.file.sync_all()?;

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

    #[test]
    fn crc32_matches_standard_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn crc32_empty_payload() {
        assert_eq!(crc32(b""), 0);
    }
}

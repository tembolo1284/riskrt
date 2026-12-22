//! Physical journal framing and accidental corruption detection.
//!
//! A frame consists of:
//!
//! - Four-byte little-endian payload length.
//! - Encoded record payload.
//! - Four-byte little-endian IEEE CRC32.
//!
//! CRC32 is not an authentication mechanism.

use std::io::{self, Read};

use super::{DurableLedgerError as Error, MAX_LEDGER_RECORD_BYTES};

const MIN_RECORD_BYTES: usize = 9;

const FRAME_OVERHEAD_BYTES: usize = 8;

pub(super) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;

    for &byte in bytes {
        crc ^= u32::from(byte);

        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();

            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }

    !crc
}

pub(super) fn read_exact(reader: &mut impl Read, bytes: &mut [u8]) -> Result<(), Error> {
    match reader.read_exact(bytes) {
        Ok(()) => Ok(()),

        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Err(Error::TruncatedFrame),

        Err(error) => Err(error.into()),
    }
}

fn validate_length(length: usize) -> Result<(), Error> {
    if !(MIN_RECORD_BYTES..=MAX_LEDGER_RECORD_BYTES).contains(&length) {
        return Err(Error::InvalidLength);
    }

    Ok(())
}

pub(super) fn encode_frame(payload: &[u8]) -> Result<Vec<u8>, Error> {
    validate_length(payload.len())?;

    let length = u32::try_from(payload.len()).map_err(|_| Error::InvalidLength)?;

    let mut frame = Vec::with_capacity(payload.len() + FRAME_OVERHEAD_BYTES);

    frame.extend_from_slice(&length.to_le_bytes());

    frame.extend_from_slice(payload);

    frame.extend_from_slice(&crc32(payload).to_le_bytes());

    Ok(frame)
}

/// Returns None only at a clean frame boundary.
pub(super) fn read_frame(reader: &mut impl Read) -> Result<Option<Vec<u8>>, Error> {
    let mut length_bytes = [0_u8; 4];

    loop {
        match reader.read(&mut length_bytes[..1]) {
            Ok(0) => return Ok(None),

            Ok(_) => break,

            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                continue;
            }

            Err(error) => return Err(error.into()),
        }
    }

    read_exact(reader, &mut length_bytes[1..])?;

    let length =
        usize::try_from(u32::from_le_bytes(length_bytes)).map_err(|_| Error::InvalidLength)?;

    validate_length(length)?;

    let mut payload = vec![0_u8; length];

    read_exact(reader, &mut payload)?;

    let mut checksum_bytes = [0_u8; 4];

    read_exact(reader, &mut checksum_bytes)?;

    let expected = u32::from_le_bytes(checksum_bytes);

    if crc32(&payload) != expected {
        return Err(Error::BadChecksum);
    }

    Ok(Some(payload))
}

pub(super) fn frame_size(payload_length: usize) -> Result<u64, Error> {
    let bytes = payload_length
        .checked_add(FRAME_OVERHEAD_BYTES)
        .ok_or(Error::ArithmeticOverflow)?;

    u64::try_from(bytes).map_err(|_| Error::ArithmeticOverflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Cursor;

    #[test]
    fn standard_crc32_reference_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926,);
    }

    #[test]
    fn complete_frame_round_trip() {
        let payload = b"ledger-record";

        let frame = encode_frame(payload).unwrap();

        let mut reader = Cursor::new(frame);

        assert_eq!(read_frame(&mut reader).unwrap().unwrap(), payload,);

        assert!(read_frame(&mut reader).unwrap().is_none());
    }

    #[test]
    fn rejects_truncated_frame() {
        let mut frame = encode_frame(b"ledger-record").unwrap();

        frame.pop();

        let mut reader = Cursor::new(frame);

        assert!(matches!(
            read_frame(&mut reader),
            Err(Error::TruncatedFrame),
        ));
    }

    #[test]
    fn rejects_checksum_mismatch() {
        let mut frame = encode_frame(b"ledger-record").unwrap();

        frame[5] ^= 1;

        let mut reader = Cursor::new(frame);

        assert!(matches!(read_frame(&mut reader), Err(Error::BadChecksum),));
    }

    #[test]
    fn rejects_oversized_length_before_allocation() {
        let bytes = u32::MAX.to_le_bytes();

        let mut reader = Cursor::new(bytes);

        assert!(matches!(read_frame(&mut reader), Err(Error::InvalidLength),));
    }
}

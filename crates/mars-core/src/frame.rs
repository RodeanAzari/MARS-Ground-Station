//! USB framing: COBS( body + CRC-16 ) + 0x00, and splitting a byte stream
//! back into frames.

use crate::packet::{DecodeError, Message};
use crc::{CRC_16_IBM_3740, Crc};
use serde::Serialize;

/// A run this long without an end marker cannot be a frame.
pub const MAX_FRAME: usize = 256;

const CRC16: Crc<u16> = Crc::<u16>::new(&CRC_16_IBM_3740);

/// The complete frame, including the final 0x00.
pub fn encode(message: &Message) -> Vec<u8> {
    let mut body = message.encode_body();
    let crc = CRC16.checksum(&body);
    body.extend(crc.to_le_bytes());
    let mut frame = cobs::encode_vec(&body);
    frame.push(0);
    frame
}

/// Decodes one frame, given without its final 0x00.
fn decode(frame: &[u8]) -> Result<Message, DecodeError> {
    let bytes = cobs::decode_vec(frame).map_err(|_| DecodeError::Cobs)?;
    let Some((body, crc)) = bytes.split_last_chunk::<2>() else {
        return Err(DecodeError::WrongLength(bytes.len()));
    };
    if CRC16.checksum(body) != u16::from_le_bytes(*crc) {
        return Err(DecodeError::Crc);
    }
    Message::decode_body(body)
}

/// How many messages decoded, and how many failed for each reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DecodeCounts {
    pub ok: u64,
    pub overflow: u64,
    pub cobs: u64,
    pub crc: u64,
    pub wrong_length: u64,
    pub unknown_type: u64,
    pub unsupported_version: u64,
    pub out_of_range: u64,
    pub bad_line: u64,
}

impl DecodeCounts {
    pub(crate) fn add_error(&mut self, error: &DecodeError) {
        let counter = match error {
            DecodeError::Overflow => &mut self.overflow,
            DecodeError::Cobs => &mut self.cobs,
            DecodeError::Crc => &mut self.crc,
            DecodeError::WrongLength(_) => &mut self.wrong_length,
            DecodeError::UnknownType(_) => &mut self.unknown_type,
            DecodeError::UnsupportedVersion(_) => &mut self.unsupported_version,
            DecodeError::OutOfRange(_) => &mut self.out_of_range,
            DecodeError::BadLine(_) => &mut self.bad_line,
        };
        *counter += 1;
    }

    pub fn errors(&self) -> u64 {
        self.overflow
            + self.cobs
            + self.crc
            + self.wrong_length
            + self.unknown_type
            + self.unsupported_version
            + self.out_of_range
            + self.bad_line
    }
}

/// Turns a byte stream, cut up in any way, into messages.
/// Call `reconnected` when the connection was interrupted.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buffer: Vec<u8>,
    /// Set after an overflow: drop everything up to the next end marker.
    skipping: bool,
    /// Set once the first end marker has been seen.
    synced: bool,
    counts: DecodeCounts,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn counts(&self) -> DecodeCounts {
        self.counts
    }

    /// Forgets the unfinished data, so that it is not joined to what the
    /// new connection sends. The counts continue.
    pub fn reconnected(&mut self) {
        *self = Self {
            counts: self.counts,
            ..Self::default()
        };
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<Message, DecodeError>> {
        let mut results = Vec::new();
        for &byte in bytes {
            if let Some(result) = self.push_byte(byte) {
                match &result {
                    Ok(_) => self.counts.ok += 1,
                    Err(error) => self.counts.add_error(error),
                }
                results.push(result);
            }
        }
        results
    }

    fn push_byte(&mut self, byte: u8) -> Option<Result<Message, DecodeError>> {
        if byte != 0 {
            if self.skipping {
                return None;
            }
            self.buffer.push(byte);
            if self.buffer.len() < MAX_FRAME {
                return None;
            }
            self.buffer.clear();
            self.skipping = true;
            return Some(Err(DecodeError::Overflow));
        }

        let first = !self.synced;
        self.synced = true;
        self.skipping = false;
        if self.buffer.is_empty() {
            return None;
        }
        let result = decode(&self.buffer);
        self.buffer.clear();
        // We usually connect in the middle of a frame. That is not an error.
        if first && result.is_err() {
            return None;
        }
        Some(result)
    }
}

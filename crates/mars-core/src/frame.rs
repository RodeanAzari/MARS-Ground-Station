//! USB framing: COBS( body + CRC-16 ) + 0x00, and splitting a byte stream
//! back into frames.

use crate::packet::{DecodeError, Message};
use crc::{CRC_16_IBM_3740, Crc};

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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeCounts {
    pub ok: u64,
    pub overflow: u64,
    pub cobs: u64,
    pub crc: u64,
    pub wrong_length: u64,
    pub unknown_type: u64,
    pub unsupported_version: u64,
    pub out_of_range: u64,
}

impl DecodeCounts {
    fn add(&mut self, result: &Result<Message, DecodeError>) {
        let counter = match result {
            Ok(_) => &mut self.ok,
            Err(DecodeError::Overflow) => &mut self.overflow,
            Err(DecodeError::Cobs) => &mut self.cobs,
            Err(DecodeError::Crc) => &mut self.crc,
            Err(DecodeError::WrongLength(_)) => &mut self.wrong_length,
            Err(DecodeError::UnknownType(_)) => &mut self.unknown_type,
            Err(DecodeError::UnsupportedVersion(_)) => &mut self.unsupported_version,
            Err(DecodeError::OutOfRange(_)) => &mut self.out_of_range,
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
    }
}

/// Turns a byte stream, cut up in any way, into messages.
/// Use a new decoder for each connection.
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

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<Message, DecodeError>> {
        let mut results = Vec::new();
        for &byte in bytes {
            if let Some(result) = self.push_byte(byte) {
                self.counts.add(&result);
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

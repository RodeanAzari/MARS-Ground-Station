//! The 24-byte flight packet and the messages carried over USB.
//! The byte layout is documented in docs/packet-format.md.

use thiserror::Error;

pub const PACKET_LEN: usize = 24;
pub const FORMAT_VERSION: u8 = 1;

/// GNSS time value meaning "no fix since power-on".
const TOW_NEVER: u32 = u32::MAX;

const TYPE_TELEMETRY: u8 = 0x01;
const TYPE_STATUS: u8 = 0x02;
const TYPE_SET_FREQUENCY: u8 = 0x10;
const TYPE_GET_STATUS: u8 = 0x11;

const TELEMETRY_LEN: usize = PACKET_LEN + 3;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecodeError {
    #[error("no end marker within {} bytes", crate::frame::MAX_FRAME)]
    Overflow,
    #[error("bad COBS framing")]
    Cobs,
    #[error("CRC mismatch")]
    Crc,
    #[error("wrong length: {0} bytes")]
    WrongLength(usize),
    #[error("unknown message type 0x{0:02x}")]
    UnknownType(u8),
    #[error("unsupported packet version {0}")]
    UnsupportedVersion(u8),
    #[error("{0} out of range")]
    OutOfRange(&'static str),
    #[error("unreadable text line: {0}")]
    BadLine(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixType {
    None = 0,
    DeadReckoning = 1,
    Fix2D = 2,
    Fix3D = 3,
}

impl FixType {
    /// Whether the position was really measured.
    pub fn is_valid(self) -> bool {
        matches!(self, Self::Fix2D | Self::Fix3D)
    }

    /// Only the low two bits are used, so every input maps to a fix type.
    fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            0 => Self::None,
            1 => Self::DeadReckoning,
            2 => Self::Fix2D,
            _ => Self::Fix3D,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Pad = 0,
    Boost = 1,
    Coast = 2,
    Descent = 3,
    Landed = 4,
}

impl Phase {
    fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => Self::Pad,
            1 => Self::Boost,
            2 => Self::Coast,
            3 => Self::Descent,
            4 => Self::Landed,
            _ => return None,
        })
    }
}

/// What the flight unit transmits, in the units it transmits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlightPacket {
    pub unit_id: u8,
    pub seq: u16,
    /// GNSS time of week of the last valid fix. `None` means there has been
    /// no fix since power-on, and then the position fields are meaningless.
    pub tow_ms: Option<u32>,
    pub lat_e7: i32,
    pub lon_e7: i32,
    /// Metres above mean sea level.
    pub alt_m: i16,
    /// Positive is down. `i16::MIN` and `i16::MAX` mean "at least this fast".
    pub descent_cms: i16,
    pub fix: FixType,
    /// 0 to 63.
    pub sats: u8,
    pub battery_mv: u16,
    pub phase: Phase,
}

impl FlightPacket {
    pub fn encode(&self) -> [u8; PACKET_LEN] {
        let mut b = [0; PACKET_LEN];
        b[0] = FORMAT_VERSION;
        b[1] = self.unit_id;
        b[2..4].copy_from_slice(&self.seq.to_le_bytes());
        b[4..8].copy_from_slice(&self.tow_ms.unwrap_or(TOW_NEVER).to_le_bytes());
        b[8..12].copy_from_slice(&self.lat_e7.to_le_bytes());
        b[12..16].copy_from_slice(&self.lon_e7.to_le_bytes());
        b[16..18].copy_from_slice(&self.alt_m.to_le_bytes());
        b[18..20].copy_from_slice(&self.descent_cms.to_le_bytes());
        b[20] = (self.fix as u8) << 6 | self.sats.min(63);
        b[21..23].copy_from_slice(&self.battery_mv.to_le_bytes());
        b[23] = self.phase as u8;
        b
    }

    /// Decodes field by field: the battery sits at an odd offset, so these
    /// bytes must never be cast onto a struct.
    pub fn decode(b: &[u8; PACKET_LEN]) -> Result<Self, DecodeError> {
        if b[0] != FORMAT_VERSION {
            return Err(DecodeError::UnsupportedVersion(b[0]));
        }
        let tow = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let packet = Self {
            unit_id: b[1],
            seq: u16::from_le_bytes([b[2], b[3]]),
            tow_ms: (tow != TOW_NEVER).then_some(tow),
            lat_e7: i32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            lon_e7: i32::from_le_bytes([b[12], b[13], b[14], b[15]]),
            alt_m: i16::from_le_bytes([b[16], b[17]]),
            descent_cms: i16::from_le_bytes([b[18], b[19]]),
            fix: FixType::from_bits(b[20] >> 6),
            sats: b[20] & 0x3f,
            battery_mv: u16::from_le_bytes([b[21], b[22]]),
            phase: Phase::from_byte(b[23]).ok_or(DecodeError::OutOfRange("flight phase"))?,
        };
        if !(-900_000_000..=900_000_000).contains(&packet.lat_e7) {
            return Err(DecodeError::OutOfRange("latitude"));
        }
        if !(-1_800_000_000..=1_800_000_000).contains(&packet.lon_e7) {
            return Err(DecodeError::OutOfRange("longitude"));
        }
        Ok(packet)
    }
}

/// A flight packet plus the signal strength the receiver measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Telemetry {
    pub packet: FlightPacket,
    pub rssi_dbm: i16,
    /// Quarter dB: 29 is 7.25 dB.
    pub snr_qdb: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusResult {
    Ok = 0,
    OutOfRange = 1,
    RadioError = 2,
}

/// Everything that travels over USB, in either direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    Telemetry(Telemetry),
    Status {
        /// Type byte of the request this answers.
        request: u8,
        result: StatusResult,
        frequency_hz: u32,
    },
    SetFrequency {
        frequency_hz: u32,
    },
    GetStatus,
}

impl Message {
    /// Type byte and payload, without the CRC.
    pub(crate) fn encode_body(&self) -> Vec<u8> {
        match self {
            Self::Telemetry(t) => {
                let mut body = vec![TYPE_TELEMETRY];
                body.extend(t.packet.encode());
                body.extend(t.rssi_dbm.to_le_bytes());
                body.extend(t.snr_qdb.to_le_bytes());
                body
            }
            Self::Status {
                request,
                result,
                frequency_hz,
            } => {
                let mut body = vec![TYPE_STATUS, *request, *result as u8];
                body.extend(frequency_hz.to_le_bytes());
                body
            }
            Self::SetFrequency { frequency_hz } => {
                let mut body = vec![TYPE_SET_FREQUENCY];
                body.extend(frequency_hz.to_le_bytes());
                body
            }
            Self::GetStatus => vec![TYPE_GET_STATUS],
        }
    }

    /// The CRC has already been checked, so a problem here means the sender
    /// speaks a different format, not that the bytes were damaged.
    pub(crate) fn decode_body(body: &[u8]) -> Result<Self, DecodeError> {
        let wrong_length = DecodeError::WrongLength(body.len());
        let Some((&kind, payload)) = body.split_first() else {
            return Err(wrong_length);
        };
        match kind {
            TYPE_TELEMETRY => {
                // Version first: another version may well have another length.
                if let Some(&version) = payload.first()
                    && version != FORMAT_VERSION
                {
                    return Err(DecodeError::UnsupportedVersion(version));
                }
                let payload: &[u8; TELEMETRY_LEN] =
                    payload.try_into().map_err(|_| wrong_length.clone())?;
                let Some((packet, &[rssi_lo, rssi_hi, snr])) =
                    payload.split_first_chunk::<PACKET_LEN>()
                else {
                    return Err(wrong_length);
                };
                Ok(Self::Telemetry(Telemetry {
                    packet: FlightPacket::decode(packet)?,
                    rssi_dbm: i16::from_le_bytes([rssi_lo, rssi_hi]),
                    snr_qdb: i8::from_le_bytes([snr]),
                }))
            }
            TYPE_STATUS => {
                let &[request, result, f0, f1, f2, f3] = payload else {
                    return Err(wrong_length);
                };
                Ok(Self::Status {
                    request,
                    result: match result {
                        0 => StatusResult::Ok,
                        1 => StatusResult::OutOfRange,
                        2 => StatusResult::RadioError,
                        _ => return Err(DecodeError::OutOfRange("status result")),
                    },
                    frequency_hz: u32::from_le_bytes([f0, f1, f2, f3]),
                })
            }
            TYPE_SET_FREQUENCY => {
                let &[f0, f1, f2, f3] = payload else {
                    return Err(wrong_length);
                };
                Ok(Self::SetFrequency {
                    frequency_hz: u32::from_le_bytes([f0, f1, f2, f3]),
                })
            }
            TYPE_GET_STATUS if payload.is_empty() => Ok(Self::GetStatus),
            TYPE_GET_STATUS => Err(wrong_length),
            other => Err(DecodeError::UnknownType(other)),
        }
    }
}

//! The prototype's text lines:
//!
//! ```text
//! seq,fixType,satellites,latitude,longitude,altitude_m,RSSI=-57.00,SNR=9.50
//! ```

use crate::frame::{DecodeCounts, MAX_FRAME};
use crate::geo::Position;
use crate::packet::{DecodeError, FixType};
use crate::reading::Reading;

#[derive(Debug, Clone, PartialEq)]
pub enum TextLine {
    Reading(Reading),
    /// Anything that isn't telemetry, such as `Radio OK` or `CRC error`.
    Message(String),
}

/// Turns a byte stream, cut up in any way, into lines.
/// Call `reconnected` when the connection was interrupted.
#[derive(Debug, Default)]
pub struct TextDecoder {
    buffer: Vec<u8>,
    /// Set after an overflow: drop everything up to the next line end.
    skipping: bool,
    /// Set once the first line end has been seen.
    synced: bool,
    counts: DecodeCounts,
}

impl TextDecoder {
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

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<TextLine, DecodeError>> {
        let mut results = Vec::new();
        for &byte in bytes {
            if let Some(result) = self.push_byte(byte) {
                match &result {
                    Ok(TextLine::Reading(_)) => self.counts.ok += 1,
                    Ok(TextLine::Message(_)) => {}
                    Err(error) => self.counts.add_error(error),
                }
                results.push(result);
            }
        }
        results
    }

    fn push_byte(&mut self, byte: u8) -> Option<Result<TextLine, DecodeError>> {
        if byte != b'\n' {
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
        let line = String::from_utf8_lossy(&self.buffer).trim().to_owned();
        self.buffer.clear();
        // We may have connected in the middle of the first line. Text has no
        // checksum: `42,3,14,...` cut to `2,3,14,...` still looks right, so
        // telemetry on the first line can't be trusted.
        if line.is_empty() || (first && line.contains(',')) {
            return None;
        }
        Some(parse_line(&line))
    }
}

fn parse_line(line: &str) -> Result<TextLine, DecodeError> {
    let is_telemetry = line.starts_with(|c: char| c.is_ascii_digit()) && line.contains(',');
    if is_telemetry {
        return parse_reading(line).map(TextLine::Reading);
    }
    // These go to the terminal, where control characters could do harm.
    let is_unsafe = |c: char| c.is_control();
    Ok(TextLine::Message(line.replace(is_unsafe, "?")))
}

fn parse_reading(line: &str) -> Result<Reading, DecodeError> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let [seq, fix, sats, lat, lon, alt, rssi, snr] = fields[..] else {
        return Err(DecodeError::BadLine("field count"));
    };
    // Keep the low 16 bits, so a wider counter also works with the
    // wrapping arithmetic used for packet loss.
    let seq = seq
        .parse::<u32>()
        .map_err(|_| DecodeError::BadLine("sequence"))? as u16;
    let fix = match fix {
        "0" => FixType::None,
        "1" => FixType::DeadReckoning,
        "2" => FixType::Fix2D,
        "3" => FixType::Fix3D,
        _ => return Err(DecodeError::BadLine("fix type")),
    };
    let position = Position {
        lat: number(lat, "latitude")?,
        lon: number(lon, "longitude")?,
    };
    if position.lat.abs() > 90.0 {
        return Err(DecodeError::OutOfRange("latitude"));
    }
    if position.lon.abs() > 180.0 {
        return Err(DecodeError::OutOfRange("longitude"));
    }
    let altitude = number(alt, "altitude")?;
    // Without a fix the coordinates are usually 0,0.
    let has_fix = fix.is_valid();
    Ok(Reading {
        seq,
        fix,
        sats: sats
            .parse()
            .map_err(|_| DecodeError::BadLine("satellites"))?,
        position: has_fix.then_some(position),
        alt_msl_m: has_fix.then_some(altitude),
        rssi_dbm: number(rssi.strip_prefix("RSSI=").unwrap_or(""), "RSSI")?,
        snr_db: number(snr.strip_prefix("SNR=").unwrap_or(""), "SNR")?,
        unit_id: None,
        tow_ms: None,
        descent: None,
        battery_v: None,
        phase: None,
    })
}

/// Rust also parses `nan` and `inf`, which are not measurements.
fn number(text: &str, name: &'static str) -> Result<f64, DecodeError> {
    text.parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
        .ok_or(DecodeError::BadLine(name))
}

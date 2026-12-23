//! One telemetry packet in everyday units, whichever format it came in.

use crate::geo::Position;
use crate::packet::{FixType, Phase, Telemetry};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DescentRate {
    /// m/s, positive is down.
    Exact(f64),
    /// The packet field was at its limit: at least this fast, same direction.
    AtLeast(f64),
}

/// `None` means the tracker did not send the value. Show it as `--`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub seq: u16,
    pub fix: FixType,
    pub sats: u8,
    /// Without a fix the binary format repeats the last known position.
    pub position: Option<Position>,
    /// Metres above mean sea level.
    pub alt_msl_m: Option<f64>,
    pub rssi_dbm: f64,
    pub snr_db: f64,
    // The prototype text format has none of these.
    pub unit_id: Option<u8>,
    pub tow_ms: Option<u32>,
    pub descent: Option<DescentRate>,
    pub battery_v: Option<f64>,
    pub phase: Option<Phase>,
}

impl From<&Telemetry> for Reading {
    fn from(t: &Telemetry) -> Self {
        let p = &t.packet;
        // Before the first fix the position fields hold zeros, not a position.
        let had_fix = p.tow_ms.is_some();
        let rate = f64::from(p.descent_cms) / 100.0;
        Self {
            seq: p.seq,
            fix: p.fix,
            sats: p.sats,
            position: had_fix.then(|| Position {
                lat: f64::from(p.lat_e7) / 1e7,
                lon: f64::from(p.lon_e7) / 1e7,
            }),
            alt_msl_m: had_fix.then_some(f64::from(p.alt_m)),
            rssi_dbm: f64::from(t.rssi_dbm),
            snr_db: f64::from(t.snr_qdb) / 4.0,
            unit_id: Some(p.unit_id),
            tow_ms: p.tow_ms,
            descent: had_fix.then_some(match p.descent_cms {
                i16::MIN | i16::MAX => DescentRate::AtLeast(rate),
                _ => DescentRate::Exact(rate),
            }),
            battery_v: Some(f64::from(p.battery_mv) / 1000.0),
            phase: Some(p.phase),
        }
    }
}

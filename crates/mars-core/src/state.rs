//! What we know about the flight so far. Time is always "ms since the
//! session started", passed in by the caller.

use crate::geo::{Position, bearing_deg, distance_m};
use crate::packet::{FixType, Phase};
use crate::reading::Reading;
use std::collections::VecDeque;

/// Packets in the "recent loss" window.
pub const RECENT_PACKETS: usize = 30;
/// A longer jump in the sequence number is a restart, not packet loss.
const MAX_JUMP: u16 = 1000;
/// Fixes averaged to find the pad.
const PAD_FIXES: usize = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StateConfig {
    /// Our tracker. If not set, the first one heard is followed.
    pub unit_id: Option<u8>,
    pub tripod: Option<Position>,
    /// Height of the ground above mean sea level.
    pub site_elevation_m: Option<f64>,
}

/// One new fix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackPoint {
    pub ms: u32,
    pub position: Position,
    /// `None` for a 2D fix.
    pub alt_msl_m: Option<f64>,
}

/// What a packet meant for the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
    Accepted,
    /// The same sequence number again.
    Duplicate,
    /// The tracker restarted, or was out of contact for very long.
    /// Loss counting starts again.
    Restarted,
    /// Someone else's tracker. Counted, otherwise ignored.
    OtherUnit,
}

/// Packet loss since the first packet or the last restart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loss {
    pub received: u64,
    pub lost: u64,
    last_seq: Option<u16>,
    /// The last packets sent, oldest first; `true` means lost.
    recent: VecDeque<bool>,
}

impl Loss {
    fn add(&mut self, seq: u16) -> Update {
        let update = match self.last_seq.map(|last| seq.wrapping_sub(last)) {
            None => Update::Accepted,
            Some(0) => return Update::Duplicate,
            Some(jump @ 1..=MAX_JUMP) => {
                self.lost += u64::from(jump - 1);
                for _ in 1..jump {
                    self.push_recent(true);
                }
                Update::Accepted
            }
            // A jump backwards wraps to a large number and also ends up here.
            Some(_) => {
                *self = Self::default();
                Update::Restarted
            }
        };
        self.last_seq = Some(seq);
        self.received += 1;
        self.push_recent(false);
        update
    }

    fn push_recent(&mut self, lost: bool) {
        if self.recent.len() == RECENT_PACKETS {
            self.recent.pop_front();
        }
        self.recent.push_back(lost);
    }

    /// Fraction lost, 0 to 1. `None` before the first packet.
    pub fn overall(&self) -> Option<f64> {
        let sent = self.received + self.lost;
        (sent > 0).then_some(self.lost as f64 / sent as f64)
    }

    /// Fraction lost of the last [`RECENT_PACKETS`] sent.
    pub fn recent(&self) -> Option<f64> {
        let lost = self.recent.iter().filter(|&&lost| lost).count();
        (!self.recent.is_empty()).then_some(lost as f64 / self.recent.len() as f64)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlightState {
    config: StateConfig,
    followed_unit: Option<u8>,
    latest: Option<Reading>,
    loss: Loss,
    packets: u64,
    duplicates: u64,
    restarts: u64,
    other_unit: u64,
    last_packet_ms: Option<u32>,
    last_fix_ms: Option<u32>,
    position: Option<Position>,
    alt_msl_m: Option<f64>,
    /// Most recent position and altitude fixes on the pad.
    pad_fixes: VecDeque<(Position, f64)>,
    track: Vec<TrackPoint>,
}

impl FlightState {
    pub fn new(config: StateConfig) -> Self {
        Self {
            config,
            followed_unit: config.unit_id,
            ..Self::default()
        }
    }

    pub fn update(&mut self, now_ms: u32, reading: &Reading) -> Update {
        if let Some(id) = reading.unit_id
            && id != *self.followed_unit.get_or_insert(id)
        {
            self.other_unit += 1;
            return Update::OtherUnit;
        }
        self.last_packet_ms = Some(now_ms);
        let update = self.loss.add(reading.seq);
        match update {
            Update::Duplicate => {
                self.duplicates += 1;
                return update;
            }
            Update::Restarted => self.restarts += 1,
            Update::Accepted | Update::OtherUnit => {}
        }

        self.packets += 1;
        let new_fix = self.is_new_fix(reading);
        if new_fix {
            self.last_fix_ms = Some(now_ms);
        }
        // If we join after the fix was lost, the repeated position is still
        // worth showing, but its age is unknown.
        if new_fix || self.position.is_none() {
            self.position = reading.position;
            // A 2D fix has no usable altitude. Keeping the previous one would
            // pass an old altitude off as current.
            self.alt_msl_m = reading.alt_msl_m.filter(|_| reading.fix != FixType::Fix2D);
        }
        if new_fix {
            self.remember_pad_fix(reading);
            if let Some(position) = self.position {
                self.track.push(TrackPoint {
                    ms: now_ms,
                    position,
                    alt_msl_m: self.alt_msl_m,
                });
            }
        }
        self.latest = Some(*reading);
        update
    }

    /// Whether the position was measured again since the previous packet.
    fn is_new_fix(&self, reading: &Reading) -> bool {
        match (reading.tow_ms, &self.latest) {
            // The tracker sends the time of its last valid fix, so a change
            // means a new fix, even if that fix has since been lost again.
            (Some(_), Some(previous)) => reading.tow_ms != previous.tow_ms,
            // The first packet, or a format without time: believe the fix type.
            _ => reading.fix.is_valid(),
        }
    }

    fn remember_pad_fix(&mut self, reading: &Reading) {
        let on_pad = matches!(reading.phase, None | Some(Phase::Pad));
        if let (true, FixType::Fix3D, Some(position), Some(altitude)) =
            (on_pad, reading.fix, reading.position, reading.alt_msl_m)
        {
            if self.pad_fixes.len() == PAD_FIXES {
                self.pad_fixes.pop_front();
            }
            self.pad_fixes.push_back((position, altitude));
        }
    }

    /// The rocket's average position and altitude on the pad.
    pub fn pad_average(&self) -> Option<(Position, f64)> {
        let &(first, _) = self.pad_fixes.front()?;
        let count = self.pad_fixes.len() as f64;
        let mean = |value: &dyn Fn(&(Position, f64)) -> f64| {
            self.pad_fixes.iter().map(value).sum::<f64>() / count
        };
        // Average the offsets from the first fix, which keeps full precision.
        let position = Position {
            lat: first.lat + mean(&|(p, _)| p.lat - first.lat),
            lon: first.lon + mean(&|(p, _)| p.lon - first.lon),
        };
        Some((position, mean(&|(_, altitude)| *altitude)))
    }

    /// Uses the pad average as the tripod's position and the ground level.
    /// Returns false if there is no fix yet.
    pub fn set_tripod_from_pad(&mut self) -> bool {
        let Some((position, altitude)) = self.pad_average() else {
            return false;
        };
        self.config.tripod = Some(position);
        self.config.site_elevation_m = Some(altitude);
        true
    }

    /// Every new fix so far, oldest first.
    pub fn track(&self) -> &[TrackPoint] {
        &self.track
    }

    pub fn config(&self) -> &StateConfig {
        &self.config
    }

    /// The last packet as sent. For the position use [`Self::position`].
    pub fn latest(&self) -> Option<&Reading> {
        self.latest.as_ref()
    }

    pub fn loss(&self) -> &Loss {
        &self.loss
    }

    /// Packets from our tracker over the whole session, without duplicates.
    pub fn packets(&self) -> u64 {
        self.packets
    }

    pub fn duplicates(&self) -> u64 {
        self.duplicates
    }

    pub fn restarts(&self) -> u64 {
        self.restarts
    }

    /// Packets from other units.
    pub fn other_unit(&self) -> u64 {
        self.other_unit
    }

    /// Time since any packet from our tracker. High: the radio link is down.
    pub fn packet_age_ms(&self, now_ms: u32) -> Option<u32> {
        self.last_packet_ms.map(|then| now_ms.saturating_sub(then))
    }

    /// Time since the position was last measured. High: GPS is lost, even if
    /// packets still arrive. `None` if we have not seen it change.
    pub fn fix_age_ms(&self, now_ms: u32) -> Option<u32> {
        self.last_fix_ms.map(|then| now_ms.saturating_sub(then))
    }

    /// Last known position. Always show it together with the fix age.
    pub fn position(&self) -> Option<Position> {
        self.position
    }

    pub fn altitude_msl_m(&self) -> Option<f64> {
        self.alt_msl_m
    }

    pub fn altitude_agl_m(&self) -> Option<f64> {
        Some(self.alt_msl_m? - self.config.site_elevation_m?)
    }

    /// Distance over the ground (m) and bearing (degrees) from the tripod.
    pub fn from_tripod(&self) -> Option<(f64, f64)> {
        let (tripod, rocket) = (self.config.tripod?, self.position?);
        Some((distance_m(tripod, rocket), bearing_deg(tripod, rocket)))
    }
}

//! Alarms during the flight.

use crate::state::FlightState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alarm {
    /// No packets: the radio link is down.
    PacketAge,
    /// The position is not being measured.
    FixLost,
    LowBattery,
    LogFailure,
    Disconnected,
}

impl Alarm {
    const ALL: [Self; 5] = [
        Self::PacketAge,
        Self::FixLost,
        Self::LowBattery,
        Self::LogFailure,
        Self::Disconnected,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlarmLimits {
    pub packet_age_s: f64,
    pub fix_age_s: f64,
    pub battery_low_v: f64,
}

impl Default for AlarmLimits {
    fn default() -> Self {
        Self {
            packet_age_s: 10.0,
            fix_age_s: 10.0,
            battery_low_v: 3.50,
        }
    }
}

// An alarm ends only when the value is this far on the good side again, so
// that a value wavering around its limit gives one alarm and not many.
const AGE_MARGIN_S: f64 = 1.0;
const BATTERY_MARGIN_V: f64 = 0.05;

/// Whether the parts around the tracker work. `None`: not in use, or unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Equipment {
    pub log_ok: Option<bool>,
    pub connected: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Alarms {
    limits: AlarmLimits,
    active: Vec<Alarm>,
}

impl Alarms {
    pub fn new(limits: AlarmLimits) -> Self {
        Self {
            limits,
            active: Vec::new(),
        }
    }

    /// In a fixed order.
    pub fn active(&self) -> &[Alarm] {
        &self.active
    }

    /// Returns true if an alarm has just started.
    pub fn update(&mut self, now_ms: u32, state: &FlightState, equipment: Equipment) -> bool {
        let active: Vec<Alarm> = Alarm::ALL
            .into_iter()
            .filter(|&alarm| {
                let already = self.active.contains(&alarm);
                self.is_triggered(alarm, already, now_ms, state, equipment)
            })
            .collect();
        let started = active.iter().any(|alarm| !self.active.contains(alarm));
        self.active = active;
        started
    }

    /// A value we have never received does not trigger an alarm: the
    /// dashboard shows it as `--`.
    fn is_triggered(
        &self,
        alarm: Alarm,
        already: bool,
        now_ms: u32,
        state: &FlightState,
        equipment: Equipment,
    ) -> bool {
        let too_old = |age_ms: Option<u32>, limit_s: f64| {
            let limit_s = if already {
                limit_s - AGE_MARGIN_S
            } else {
                limit_s
            };
            age_ms.is_some_and(|ms| f64::from(ms) / 1000.0 > limit_s)
        };
        match alarm {
            Alarm::PacketAge => too_old(state.packet_age_ms(now_ms), self.limits.packet_age_s),
            Alarm::FixLost => {
                state.latest().is_some_and(|r| !r.fix.is_valid())
                    || too_old(state.fix_age_ms(now_ms), self.limits.fix_age_s)
            }
            Alarm::LowBattery => {
                let margin = if already { BATTERY_MARGIN_V } else { 0.0 };
                let limit = self.limits.battery_low_v + margin;
                let volts = state.latest().and_then(|r| r.battery_v);
                volts.is_some_and(|v| v < limit)
            }
            Alarm::LogFailure => equipment.log_ok == Some(false),
            Alarm::Disconnected => equipment.connected == Some(false),
        }
    }
}

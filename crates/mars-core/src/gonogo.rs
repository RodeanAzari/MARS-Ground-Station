//! The checks before launch. Missing data is UNKNOWN, never GO.

use crate::packet::FixType;
use crate::state::{FlightState, RECENT_PACKETS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Go,
    NoGo,
    Unknown,
    /// Shown for information, without a limit. Does not affect the result.
    NoLimit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub verdict: Verdict,
    /// The measured value and the limit, for the operator to read.
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub min_sats: u8,
    pub max_fix_age_s: f64,
    pub max_packet_age_s: f64,
    pub max_loss_percent: f64,
    pub battery_min_v: f64,
    /// To be set after the range test.
    pub min_rssi_dbm: Option<f64>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            min_sats: 6,
            max_fix_age_s: 5.0,
            max_packet_age_s: 5.0,
            max_loss_percent: 10.0,
            battery_min_v: 3.90,
            min_rssi_dbm: None,
        }
    }
}

/// `log_ok` is `None` when nothing is being recorded, as in a replay.
pub fn checks(
    state: &FlightState,
    now_ms: u32,
    log_ok: Option<bool>,
    limits: &Limits,
) -> Vec<Check> {
    let latest = state.latest();
    let age_s = |age: Option<u32>| age.map(|ms| f64::from(ms) / 1000.0);
    let config = state.config();
    let recent_loss = state
        .loss()
        .recent()
        .filter(|_| state.loss().received >= RECENT_PACKETS as u64)
        .map(|loss| loss * 100.0);

    let mut signal = check(
        "Signal",
        latest.map(|r| r.rssi_dbm),
        |v| limits.min_rssi_dbm.is_none_or(|min| *v >= min),
        |v| match limits.min_rssi_dbm {
            Some(min) => format!("{v:.0} dBm (min {min:.0})"),
            None => format!("{v:.0} dBm (no limit set)"),
        },
    );
    if limits.min_rssi_dbm.is_none() {
        signal.verdict = Verdict::NoLimit;
    }

    let heard_unit = latest.and_then(|r| r.unit_id);
    let unit = match (config.unit_id, heard_unit) {
        (None, Some(heard)) => unknown("Unit ID", format!("heard {heard}, none in mars.toml")),
        (None, None) => unknown("Unit ID", "none in mars.toml".to_owned()),
        // The state only accepts packets from the configured unit.
        (Some(ours), None) if state.other_unit() > 0 => Check {
            name: "Unit ID",
            verdict: Verdict::NoGo,
            detail: format!("only other units heard, not {ours}"),
        },
        (Some(ours), heard) => check(
            "Unit ID",
            heard,
            |heard| *heard == ours,
            |heard| format!("{heard} (ours is {ours})"),
        ),
    };

    let site = match (config.tripod, config.site_elevation_m) {
        (Some(_), Some(elevation)) => Check {
            name: "Tripod and site",
            verdict: Verdict::Go,
            detail: format!("set, ground at {elevation:.0} m MSL"),
        },
        _ => unknown("Tripod and site", "not set, press t on the pad".to_owned()),
    };

    vec![
        check(
            "Fix",
            latest.map(|r| r.fix),
            |fix| *fix == FixType::Fix3D,
            |fix| {
                match fix {
                    FixType::None => "none",
                    FixType::DeadReckoning => "dead reckoning",
                    FixType::Fix2D => "2D",
                    FixType::Fix3D => "3D",
                }
                .to_owned()
            },
        ),
        check(
            "Satellites",
            latest.map(|r| r.sats),
            |sats| *sats >= limits.min_sats,
            |sats| format!("{sats} (min {})", limits.min_sats),
        ),
        check(
            "Fix age",
            age_s(state.fix_age_ms(now_ms)),
            |age| *age < limits.max_fix_age_s,
            |age| format!("{age:.1} s (under {:.0})", limits.max_fix_age_s),
        ),
        check(
            "Packet age",
            age_s(state.packet_age_ms(now_ms)),
            |age| *age < limits.max_packet_age_s,
            |age| format!("{age:.1} s (under {:.0})", limits.max_packet_age_s),
        ),
        check(
            "Loss, last 30",
            recent_loss,
            |loss| *loss <= limits.max_loss_percent,
            |loss| format!("{loss:.1} % (max {:.0})", limits.max_loss_percent),
        ),
        check(
            "Battery",
            latest.and_then(|r| r.battery_v),
            |volts| *volts >= limits.battery_min_v,
            |volts| format!("{volts:.2} V (min {:.2})", limits.battery_min_v),
        ),
        signal,
        check(
            "Raw log",
            log_ok,
            |ok| *ok,
            |ok| if *ok { "writing" } else { "WRITE FAILED" }.to_owned(),
        ),
        unit,
        site,
    ]
}

/// GO only if every check that has a limit is GO.
pub fn overall(checks: &[Check]) -> Verdict {
    let any = |verdict| checks.iter().any(|c| c.verdict == verdict);
    if any(Verdict::NoGo) {
        Verdict::NoGo
    } else if any(Verdict::Unknown) || !any(Verdict::Go) {
        Verdict::Unknown
    } else {
        Verdict::Go
    }
}

fn unknown(name: &'static str, detail: String) -> Check {
    Check {
        name,
        verdict: Verdict::Unknown,
        detail,
    }
}

fn check<T>(
    name: &'static str,
    value: Option<T>,
    is_go: impl Fn(&T) -> bool,
    detail: impl Fn(&T) -> String,
) -> Check {
    match value {
        None => unknown(name, "--".to_owned()),
        Some(value) => Check {
            name,
            verdict: if is_go(&value) {
                Verdict::Go
            } else {
                Verdict::NoGo
            },
            detail: detail(&value),
        },
    }
}

use crate::report;
use anyhow::{Context, Result, bail};
use mars_core::rawlog::Log;
use mars_core::session::Session;
use mars_core::state::StateConfig;
use std::path::Path;
use std::str::FromStr;
use std::thread::sleep;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speed {
    Times(f64),
    Max,
}

impl FromStr for Speed {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if text == "max" {
            return Ok(Self::Max);
        }
        match text.parse() {
            Ok(times) if (0.01..=10_000.0).contains(&times) => Ok(Self::Times(times)),
            _ => Err("use a number from 0.01 to 10000, or \"max\"".to_owned()),
        }
    }
}

impl Speed {
    /// How long after the start of the replay a record is due.
    fn due(self, ms_since_start: u32) -> Duration {
        match self {
            Self::Times(times) => {
                Duration::from_secs_f64(f64::from(ms_since_start) / 1000.0 / times)
            }
            Self::Max => Duration::ZERO,
        }
    }
}

pub fn run(path: &Path, speed: Speed) -> Result<()> {
    let log = Log::open(path).with_context(|| format!("cannot read {}", path.display()))?;
    let Some(header) = log.header else {
        bail!(
            "{} was cut off before any data was recorded",
            path.display()
        );
    };
    if let Some(offset) = log.damaged_at {
        eprintln!(
            "WARNING: the log is damaged or cut off at byte {offset}; using what comes before"
        );
    }
    println!("REPLAY of {}, not a live flight", path.display());

    // The log says how to read it, not the user or the config.
    let mut session = Session::new(header.format, StateConfig::default());
    let started = Instant::now();
    let mut now_ms = 0;
    for record in &log.records {
        now_ms = record.ms_since_start;
        sleep(speed.due(now_ms).saturating_sub(started.elapsed()));
        // The state sees the recorded time, so ages come out as they did live.
        for event in session.receive(now_ms, &record.bytes) {
            report::packet(now_ms, &event, &session.state);
            report::problem(now_ms, &event);
        }
    }
    report::summary(&session, now_ms);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_scales_the_recorded_times() {
        let due = |text: &str, ms| text.parse::<Speed>().unwrap().due(ms);
        assert_eq!(due("1", 2500), Duration::from_millis(2500));
        assert_eq!(due("10", 2500), Duration::from_millis(250));
        assert_eq!(due("0.5", 2500), Duration::from_millis(5000));
        assert_eq!(due("max", u32::MAX), Duration::ZERO);
    }

    #[test]
    fn unusable_speeds_are_refused() {
        for text in ["0", "-1", "nan", "inf", "1e300", "fast", ""] {
            assert!(text.parse::<Speed>().is_err(), "{text}");
        }
    }
}

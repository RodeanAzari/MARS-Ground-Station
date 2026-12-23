//! How values are written, on the dashboard and as plain text.

use mars_core::estimator::Landing;
use mars_core::packet::{FixType, Phase};
use mars_core::reading::DescentRate;
use mars_core::session::{Event, Session};
use mars_core::state::{FlightState, Update};

/// A value the tracker did not send is `--`, never zero.
pub fn or_dashes<T>(value: Option<T>, show: impl Fn(T) -> String) -> String {
    value.map_or_else(|| "--".to_owned(), show)
}

pub fn seconds(ms: u32) -> String {
    format!("{:.1} s", f64::from(ms) / 1000.0)
}

pub fn percent(fraction: f64) -> String {
    format!("{:.1} %", fraction * 100.0)
}

pub fn position(state: &FlightState) -> String {
    or_dashes(state.position(), |p| format!("{:.7}, {:.7}", p.lat, p.lon))
}

pub const SINGLE_STAGE: &str = "SINGLE-STAGE ESTIMATE: main ignored";

/// An area, never only a point.
pub fn landing(landing: &Landing) -> String {
    let center = landing.center;
    format!(
        "{:.7}, {:.7}   95 % radius {:.0} m",
        center.lat, center.lon, landing.radius_m
    )
}

fn altitude(state: &FlightState) -> String {
    or_dashes(state.altitude_msl_m(), |m| format!("{m:.0} m MSL"))
}

pub fn phase(phase: Phase) -> String {
    match phase {
        Phase::Pad => "PAD",
        Phase::Boost => "BOOST",
        Phase::Coast => "COAST",
        Phase::Descent => "DESCENT",
        Phase::Landed => "LANDED",
    }
    .to_owned()
}

pub fn fix(fix: FixType) -> &'static str {
    match fix {
        FixType::None => "NO FIX",
        FixType::DeadReckoning => "DR",
        FixType::Fix2D => "2D",
        FixType::Fix3D => "3D",
    }
}

pub fn descent(rate: DescentRate) -> String {
    match rate {
        // Rounding would show a tiny upward speed as "-0.0".
        DescentRate::Exact(ms) if ms.abs() < 0.05 => "0.0 m/s".to_owned(),
        DescentRate::Exact(ms) => format!("{ms:.1} m/s"),
        DescentRate::AtLeast(ms) => format!("{ms:.0} m/s or faster"),
    }
}

/// One line per packet from our tracker.
pub fn packet(now_ms: u32, event: &Event, state: &FlightState) {
    let Event::Telemetry(reading, Update::Accepted | Update::Restarted) = event else {
        return;
    };
    println!(
        "{:>8}  seq {:<5} {:<7} {:<6} alt {:<11} descent {:<10} pos {:<24} fix age {:<7} RSSI {:.0} dBm",
        seconds(now_ms),
        reading.seq,
        or_dashes(reading.phase, phase),
        fix(reading.fix),
        altitude(state),
        or_dashes(reading.descent, descent),
        position(state),
        or_dashes(state.fix_age_ms(now_ms), seconds),
        reading.rssi_dbm,
    );
}

/// Anything the user should know that isn't ordinary telemetry.
pub fn notice(event: &Event) -> Option<String> {
    match event {
        Event::Telemetry(_, Update::Restarted) => {
            Some("NOTICE: the tracker restarted; loss count starts again".to_owned())
        }
        Event::ReceiverMessage(text) => Some(format!("receiver: {text}")),
        Event::Error(error) => Some(format!("decode error: {error}")),
        Event::Telemetry(..) | Event::Status { .. } => None,
    }
}

pub fn summary(session: &Session, now_ms: u32) {
    let state = &session.state;
    println!("packets decoded    {}", session.counts().ok);
    println!("decode errors      {}", session.counts().errors());
    println!("packets lost       {}", state.loss().lost);
    println!(
        "loss               {}",
        or_dashes(state.loss().overall(), percent)
    );
    println!("duplicates         {}", state.duplicates());
    println!("tracker restarts   {}", state.restarts());
    println!("from other units   {}", state.other_unit());
    println!("last position      {}", position(state));
    println!("last altitude      {}", altitude(state));
    if let Some(landing) = session.predicted_landing() {
        println!("landing area       {}", self::landing(landing));
        println!(
            "  predicted        {} before the end",
            seconds(now_ms.saturating_sub(landing.made_ms))
        );
        if landing.single_stage {
            println!("  {SINGLE_STAGE}");
        }
    }
    println!(
        "fix age at end     {}",
        or_dashes(state.fix_age_ms(now_ms), seconds)
    );
}

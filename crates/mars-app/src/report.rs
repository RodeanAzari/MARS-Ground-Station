//! Plain text output for `replay` and `simulate`.

use mars_core::packet::{FixType, Phase};
use mars_core::reading::DescentRate;
use mars_core::session::{Event, Session};
use mars_core::state::{FlightState, Update};

/// A value the tracker did not send is `--`, never zero.
fn or_dashes<T>(value: Option<T>, show: impl Fn(T) -> String) -> String {
    value.map_or_else(|| "--".to_owned(), show)
}

fn seconds(ms: u32) -> String {
    format!("{:.1} s", f64::from(ms) / 1000.0)
}

fn percent(fraction: f64) -> String {
    format!("{:.1} %", fraction * 100.0)
}

fn position(state: &FlightState) -> String {
    or_dashes(state.position(), |p| format!("{:.7}, {:.7}", p.lat, p.lon))
}

fn altitude(state: &FlightState) -> String {
    or_dashes(state.altitude_msl_m(), |m| format!("{m:.0} m MSL"))
}

/// One line per packet from our tracker.
pub fn packet(now_ms: u32, event: &Event, state: &FlightState) {
    let Event::Telemetry(reading, Update::Accepted | Update::Restarted) = event else {
        return;
    };
    let phase = or_dashes(reading.phase, |phase| {
        match phase {
            Phase::Pad => "PAD",
            Phase::Boost => "BOOST",
            Phase::Coast => "COAST",
            Phase::Descent => "DESCENT",
            Phase::Landed => "LANDED",
        }
        .to_owned()
    });
    let fix = match reading.fix {
        FixType::None => "NO FIX",
        FixType::DeadReckoning => "DR",
        FixType::Fix2D => "2D",
        FixType::Fix3D => "3D",
    };
    let descent = or_dashes(reading.descent, |rate| match rate {
        DescentRate::Exact(ms) => format!("{ms:.1} m/s"),
        DescentRate::AtLeast(ms) => format!("{ms:.0} m/s or faster"),
    });
    println!(
        "{:>8}  seq {:<5} {:<7} {:<6} alt {:<11} descent {:<10} pos {:<24} fix age {:<7} RSSI {:.0} dBm",
        seconds(now_ms),
        reading.seq,
        phase,
        fix,
        altitude(state),
        descent,
        position(state),
        or_dashes(state.fix_age_ms(now_ms), seconds),
        reading.rssi_dbm,
    );
}

/// Anything the user should know that isn't ordinary telemetry.
pub fn problem(now_ms: u32, event: &Event) {
    let at = seconds(now_ms);
    match event {
        Event::Telemetry(_, Update::Restarted) => {
            println!("{at:>8}  NOTICE: the tracker restarted; loss count starts again");
        }
        Event::ReceiverMessage(text) => println!("{at:>8}  receiver: {text}"),
        Event::Error(error) => println!("{at:>8}  decode error: {error}"),
        Event::Telemetry(..) | Event::Status { .. } => {}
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
    println!(
        "fix age at end     {}",
        or_dashes(state.fix_age_ms(now_ms), seconds)
    );
}

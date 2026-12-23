#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::geo::Position;
use mars_core::gonogo::{Check, Limits, Verdict, checks, overall};
use mars_core::packet::{FixType, Phase};
use mars_core::reading::{DescentRate, Reading};
use mars_core::state::{FlightState, StateConfig};

const PAD: Position = Position {
    lat: 48.4758,
    lon: -81.3305,
};
const CONFIG: StateConfig = StateConfig {
    unit_id: Some(7),
    tripod: Some(PAD),
    site_elevation_m: Some(295.0),
};

fn reading(seq: u16) -> Reading {
    Reading {
        seq,
        fix: FixType::Fix3D,
        sats: 6,
        position: Some(PAD),
        alt_msl_m: Some(295.0),
        rssi_dbm: -60.0,
        snr_db: 9.0,
        unit_id: Some(7),
        tow_ms: Some(u32::from(seq) * 2000),
        descent: Some(DescentRate::Exact(0.0)),
        battery_v: Some(3.90),
        phase: Some(Phase::Pad),
    }
}

/// `packets` packets, each changed by `change`, all received at time 0.
fn state(config: StateConfig, packets: u16, change: impl Fn(&mut Reading)) -> FlightState {
    let mut state = FlightState::new(config);
    for seq in 1..=packets {
        let mut reading = reading(seq);
        change(&mut reading);
        state.update(0, &reading);
    }
    state
}

fn run(state: &FlightState, now_ms: u32) -> Vec<Check> {
    checks(state, now_ms, Some(true), &Limits::default())
}

/// The checks that are not GO, leaving out those without a limit.
fn not_go(checks: &[Check]) -> Vec<(&'static str, Verdict)> {
    checks
        .iter()
        .filter(|c| !matches!(c.verdict, Verdict::Go | Verdict::NoLimit))
        .map(|c| (c.name, c.verdict))
        .collect()
}

#[test]
fn everything_exactly_on_its_limit_is_go() {
    let result = run(&state(CONFIG, 30, |_| {}), 4999);
    assert_eq!(not_go(&result), []);
    assert_eq!(result.len(), 10);
    assert_eq!(overall(&result), Verdict::Go);
}

#[test]
fn nothing_received_is_unknown_everywhere() {
    let state = FlightState::new(StateConfig::default());
    let result = checks(&state, 0, None, &Limits::default());
    assert!(result.iter().all(|c| c.verdict != Verdict::Go));
    assert_eq!(not_go(&result).len(), 9);
    assert_eq!(overall(&result), Verdict::Unknown);
}

type Change = fn(&mut Reading);

#[test]
fn each_bad_value_is_no_go() {
    use Verdict::NoGo;
    let cases: [(Change, &[(&str, Verdict)]); 4] = [
        (|r| r.fix = FixType::Fix2D, &[("Fix", NoGo)]),
        (|r| r.sats = 5, &[("Satellites", NoGo)]),
        (|r| r.battery_v = Some(3.899), &[("Battery", NoGo)]),
        // 28 packets lost out of every 30 sent.
        (|r| r.seq *= 15, &[("Loss, last 30", NoGo)]),
    ];
    for (change, expected) in cases {
        let result = run(&state(CONFIG, 30, change), 0);
        assert_eq!(not_go(&result), expected);
        assert_eq!(overall(&result), NoGo);
    }
    let old = run(&state(CONFIG, 30, |_| {}), 5000);
    assert_eq!(not_go(&old), [("Fix age", NoGo), ("Packet age", NoGo)]);

    let good = state(CONFIG, 30, |_| {});
    let result = checks(&good, 0, Some(false), &Limits::default());
    assert_eq!(not_go(&result), [("Raw log", NoGo)]);
}

#[test]
fn each_missing_value_is_unknown() {
    use Verdict::Unknown;
    let no_unit = StateConfig {
        unit_id: None,
        ..CONFIG
    };
    let no_tripod = StateConfig {
        tripod: None,
        ..CONFIG
    };
    let no_elevation = StateConfig {
        site_elevation_m: None,
        ..CONFIG
    };
    let nothing: Change = |_| {};
    let cases: [(StateConfig, u16, Change, &str); 6] = [
        (CONFIG, 30, |r| r.battery_v = None, "Battery"),
        (CONFIG, 30, |r| r.unit_id = None, "Unit ID"),
        (CONFIG, 29, nothing, "Loss, last 30"),
        (no_unit, 30, nothing, "Unit ID"),
        (no_tripod, 30, nothing, "Tripod and site"),
        (no_elevation, 30, nothing, "Tripod and site"),
    ];
    for (config, packets, change, name) in cases {
        let result = run(&state(config, packets, change), 0);
        assert_eq!(not_go(&result), [(name, Unknown)]);
        assert_eq!(overall(&result), Unknown);
    }

    let never_fixed = state(CONFIG, 30, |r| {
        r.fix = FixType::None;
        r.tow_ms = None;
        r.position = None;
    });
    let result = run(&never_fixed, 0);
    assert_eq!(
        not_go(&result),
        [("Fix", Verdict::NoGo), ("Fix age", Unknown)]
    );
    assert_eq!(overall(&result), Verdict::NoGo);

    let good = state(CONFIG, 30, |_| {});
    let result = checks(&good, 0, None, &Limits::default());
    assert_eq!(not_go(&result), [("Raw log", Unknown)]);
}

#[test]
fn hearing_only_another_unit_is_no_go() {
    let result = run(&state(CONFIG, 30, |r| r.unit_id = Some(9)), 0);
    assert!(not_go(&result).contains(&("Unit ID", Verdict::NoGo)));
}

#[test]
fn signal_counts_only_once_it_has_a_limit() {
    let state = state(CONFIG, 30, |_| {});
    for (min_rssi_dbm, expected) in [
        (None, Verdict::NoLimit),
        (Some(-60.0), Verdict::Go),
        (Some(-59.0), Verdict::NoGo),
    ] {
        let limits = Limits {
            min_rssi_dbm,
            ..Limits::default()
        };
        let result = checks(&state, 0, Some(true), &limits);
        let signal = result.iter().find(|c| c.name == "Signal").unwrap();
        assert_eq!(signal.verdict, expected);
    }
}

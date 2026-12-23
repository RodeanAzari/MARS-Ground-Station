#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::alarms::{Alarm, AlarmLimits, Alarms, Equipment};
use mars_core::packet::FixType;
use mars_core::reading::Reading;
use mars_core::state::FlightState;

const FINE: Equipment = Equipment {
    log_ok: Some(true),
    connected: Some(true),
};

fn reading(seq: u16) -> Reading {
    Reading {
        seq,
        fix: FixType::Fix3D,
        sats: 9,
        position: None,
        alt_msl_m: None,
        rssi_dbm: -60.0,
        snr_db: 9.0,
        unit_id: Some(7),
        tow_ms: Some(u32::from(seq)),
        descent: None,
        battery_v: Some(4.0),
        phase: None,
    }
}

#[test]
fn silence_starts_the_alarm_just_after_10_seconds() {
    let mut alarms = Alarms::default();
    let mut state = FlightState::default();
    // Never heard anything: unknown, not an alarm.
    assert!(!alarms.update(60_000, &state, FINE));
    assert_eq!(alarms.active(), []);

    state.update(60_000, &reading(1));
    assert!(!alarms.update(70_000, &state, FINE));
    assert!(alarms.update(70_001, &state, FINE));
    assert_eq!(alarms.active(), [Alarm::PacketAge, Alarm::FixLost]);
    assert!(!alarms.update(80_000, &state, FINE), "starts only once");
    state.update(80_000, &reading(2));
    assert!(!alarms.update(80_000, &state, FINE));
    assert_eq!(alarms.active(), []);
    // And can start again.
    assert!(alarms.update(90_001, &state, FINE));
}

#[test]
fn a_lost_fix_is_an_alarm_although_packets_arrive() {
    for fix in [FixType::None, FixType::DeadReckoning] {
        let mut alarms = Alarms::default();
        let mut state = FlightState::default();
        state.update(0, &reading(1));
        assert!(!alarms.update(0, &state, FINE));
        state.update(2000, &Reading { fix, ..reading(2) });
        assert!(alarms.update(2000, &state, FINE));
        assert_eq!(alarms.active(), [Alarm::FixLost]);
        state.update(4000, &reading(3));
        alarms.update(4000, &state, FINE);
        assert_eq!(alarms.active(), []);
    }
    // A frozen GPS still claims a fix, so the age has to catch it.
    let mut alarms = Alarms::default();
    let mut state = FlightState::default();
    for i in 0..8_u16 {
        let now = u32::from(i) * 2000;
        let frozen = Reading {
            tow_ms: Some(5),
            ..reading(i)
        };
        state.update(now, &frozen);
        let started = alarms.update(now, &state, FINE);
        assert_eq!(started, now == 12_000, "at {now}");
    }
}

#[test]
fn a_voltage_around_the_limit_gives_one_alarm() {
    let mut alarms = Alarms::default();
    let mut state = FlightState::default();
    let volts = [3.50, 3.49, 3.51, 3.49, 3.54, 3.50, 3.55, 3.52, 3.49];
    let expected = [
        (false, false),
        (true, true),
        (false, true),
        (false, true),
        (false, true),
        (false, true),
        (false, false),
        (false, false),
        (true, true),
    ];
    for (seq, (volts, (started, active))) in volts.into_iter().zip(expected).enumerate() {
        let reading = Reading {
            battery_v: Some(volts),
            ..reading(seq as u16)
        };
        state.update(0, &reading);
        assert_eq!(alarms.update(0, &state, FINE), started, "{volts} V");
        assert_eq!(!alarms.active().is_empty(), active, "{volts} V");
    }
    // The prototype does not send a voltage.
    let unknown = Reading {
        battery_v: None,
        ..reading(100)
    };
    let mut state = FlightState::default();
    state.update(0, &unknown);
    assert!(!Alarms::default().update(0, &state, FINE));
}

#[test]
fn log_and_connection_problems_are_alarms() {
    let state = FlightState::default();
    let mut alarms = Alarms::default();
    assert!(!alarms.update(0, &state, Equipment::default()));
    let log_failed = Equipment {
        log_ok: Some(false),
        ..FINE
    };
    assert!(alarms.update(0, &state, log_failed));
    assert_eq!(alarms.active(), [Alarm::LogFailure]);
    // A second alarm rings although the first is still active.
    let both = Equipment {
        log_ok: Some(false),
        connected: Some(false),
    };
    assert!(alarms.update(0, &state, both));
    assert_eq!(alarms.active(), [Alarm::LogFailure, Alarm::Disconnected]);
    assert!(!alarms.update(0, &state, FINE));
    assert_eq!(alarms.active(), []);
}

#[test]
fn the_limits_can_be_changed() {
    let mut alarms = Alarms::new(AlarmLimits {
        packet_age_s: 4.0,
        battery_low_v: 4.1,
        ..AlarmLimits::default()
    });
    let mut state = FlightState::default();
    state.update(0, &reading(1));
    alarms.update(4001, &state, FINE);
    assert_eq!(alarms.active(), [Alarm::PacketAge, Alarm::LowBattery]);
}

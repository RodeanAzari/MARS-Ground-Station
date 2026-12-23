#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::geo::Position;
use mars_core::packet::{FixType, FlightPacket, Phase, Telemetry};
use mars_core::reading::{DescentRate, Reading};
use mars_core::state::{FlightState, StateConfig, Update};

const PAD: Position = Position {
    lat: 48.4758,
    lon: -81.3305,
};

/// A normal binary-format packet with a fresh 3D fix.
fn reading(seq: u16) -> Reading {
    Reading {
        seq,
        fix: FixType::Fix3D,
        sats: 12,
        position: Some(PAD),
        alt_msl_m: Some(300.0),
        rssi_dbm: -60.0,
        snr_db: 9.0,
        unit_id: Some(7),
        tow_ms: Some(1_000_000 + u32::from(seq) * 2000),
        descent: Some(DescentRate::Exact(0.0)),
        battery_v: Some(4.0),
        phase: Some(Phase::Pad),
    }
}

fn feed(state: &mut FlightState, seqs: impl IntoIterator<Item = u16>) -> Vec<Update> {
    seqs.into_iter()
        .map(|seq| state.update(0, &reading(seq)))
        .collect()
}

fn counts(state: &FlightState) -> (u64, u64) {
    (state.loss().received, state.loss().lost)
}

#[test]
fn nothing_is_known_before_the_first_packet() {
    let state = FlightState::new(StateConfig::default());
    assert_eq!(state.packet_age_ms(5000), None);
    assert_eq!(state.fix_age_ms(5000), None);
    assert_eq!(state.position(), None);
    assert_eq!(state.altitude_msl_m(), None);
    assert_eq!(state.loss().overall(), None);
    assert_eq!(state.loss().recent(), None);
}

#[test]
fn gaps_are_lost_packets() {
    let mut state = FlightState::default();
    // The first number says nothing about loss.
    feed(&mut state, [100, 101, 104, 105]);
    assert_eq!(counts(&state), (4, 2));
    assert_eq!(state.loss().overall(), Some(2.0 / 6.0));
}

#[test]
fn the_sequence_number_wraps_without_loss() {
    let mut state = FlightState::default();
    feed(&mut state, [65534, 65535, 0, 1]);
    assert_eq!(counts(&state), (4, 0));
    feed(&mut state, [65535]);
    assert_eq!(state.restarts(), 1);

    let mut state = FlightState::default();
    feed(&mut state, [65534, 2]);
    assert_eq!(counts(&state), (2, 3));
}

#[test]
fn a_repeated_number_is_a_duplicate() {
    let mut state = FlightState::default();
    let updates = feed(&mut state, [5, 5, 5, 6]);
    assert_eq!(updates[1..3], [Update::Duplicate; 2]);
    assert_eq!(counts(&state), (2, 0));
    assert_eq!(state.duplicates(), 2);
}

#[test]
fn a_long_jump_or_a_step_back_is_a_restart() {
    let mut state = FlightState::default();
    assert_eq!(feed(&mut state, [10, 1010])[1], Update::Accepted);
    assert_eq!(counts(&state), (2, 999));

    for (from, to) in [(10, 1011), (500, 0), (500, 499), (0, 40_000)] {
        let mut state = FlightState::default();
        feed(&mut state, [from - from.min(3), from]);
        assert_eq!(feed(&mut state, [to]), [Update::Restarted], "{from}, {to}");
        // Counting starts again with this packet.
        assert_eq!(counts(&state), (1, 0));
        assert_eq!(state.loss().recent(), Some(0.0));
        assert_eq!(state.restarts(), 1);
        feed(&mut state, [to + 2]);
        assert_eq!(counts(&state), (2, 1));
    }
}

#[test]
fn recent_loss_covers_the_last_30_packets_sent() {
    let mut state = FlightState::default();
    // 1 to 9 are lost.
    feed(&mut state, [0, 10]);
    assert_eq!(state.loss().recent(), Some(9.0 / 11.0));
    feed(&mut state, 11..=30);
    assert_eq!(state.loss().recent(), Some(9.0 / 30.0));
    feed(&mut state, 31..=38);
    assert_eq!(state.loss().recent(), Some(1.0 / 30.0));
    feed(&mut state, 39..=39);
    assert_eq!(state.loss().recent(), Some(0.0));
    assert_eq!(state.loss().overall(), Some(9.0 / 40.0));
}

#[test]
fn packet_age_counts_from_the_last_packet() {
    let mut state = FlightState::default();
    state.update(1000, &reading(1));
    assert_eq!(state.packet_age_ms(1000), Some(0));
    assert_eq!(state.packet_age_ms(13_500), Some(12_500));
    // A duplicate still proves that the link works.
    state.update(13_500, &reading(1));
    assert_eq!(state.packet_age_ms(13_500), Some(0));
    assert_eq!(state.fix_age_ms(13_500), Some(12_500));
}

/// The tracker keeps transmitting its last position without a fix.
#[test]
fn fix_age_keeps_rising_while_packets_arrive_without_a_fix() {
    let mut state = FlightState::default();
    state.update(2000, &reading(1));
    let tow_ms = reading(1).tow_ms;
    for i in 1..10_u16 {
        let now = 2000 + u32::from(i) * 2000;
        let lost = Reading {
            fix: FixType::None,
            tow_ms,
            ..reading(1 + i)
        };
        state.update(now, &lost);
        assert_eq!(state.packet_age_ms(now), Some(0));
        assert_eq!(state.fix_age_ms(now), Some(now - 2000));
        assert_eq!(state.position(), Some(PAD));
    }
    state.update(30_000, &reading(20));
    assert_eq!(state.fix_age_ms(30_000), Some(0));
}

/// A frozen GPS that still claims a fix must not look healthy.
#[test]
fn a_repeated_gnss_time_is_not_a_new_fix() {
    let mut state = FlightState::default();
    state.update(0, &reading(1));
    let frozen = Reading {
        tow_ms: reading(1).tow_ms,
        position: Some(Position { lat: 48.5, ..PAD }),
        ..reading(2)
    };
    state.update(2000, &frozen);
    assert_eq!(state.fix_age_ms(2000), Some(2000));
    // The position shown must be the one that the age belongs to.
    assert_eq!(state.position(), Some(PAD));
}

#[test]
fn a_fix_that_was_only_in_a_lost_packet_still_counts() {
    let without_fix = |seq, tow_ms| Reading {
        fix: FixType::None,
        tow_ms,
        ..reading(seq)
    };
    // The first fix ever, or a later one: the GNSS time has changed.
    for before in [None, Some(1000)] {
        let mut state = FlightState::default();
        state.update(0, &without_fix(1, before));
        state.update(4000, &without_fix(3, Some(3000)));
        assert_eq!(state.fix_age_ms(5000), Some(1000));
    }
}

#[test]
fn joining_after_the_fix_was_lost_gives_a_position_of_unknown_age() {
    let mut state = FlightState::default();
    let held = Reading {
        fix: FixType::None,
        ..reading(50)
    };
    state.update(0, &held);
    assert_eq!(state.position(), Some(PAD));
    assert_eq!(state.fix_age_ms(9000), None);
}

#[test]
fn a_restart_without_a_fix_keeps_the_last_known_position() {
    let mut state = FlightState::default();
    state.update(0, &reading(500));
    let rebooted = Reading {
        fix: FixType::None,
        tow_ms: None,
        position: None,
        alt_msl_m: None,
        ..reading(0)
    };
    assert_eq!(state.update(6000, &rebooted), Update::Restarted);
    assert_eq!(state.position(), Some(PAD));
    assert_eq!(state.fix_age_ms(6000), Some(6000));
}

#[test]
fn a_2d_fix_updates_the_position_but_has_no_altitude() {
    let mut state = FlightState::default();
    state.update(0, &reading(1));
    let moved = Position { lat: 48.5, ..PAD };
    let flat = Reading {
        fix: FixType::Fix2D,
        position: Some(moved),
        ..reading(2)
    };
    state.update(2000, &flat);
    assert_eq!(state.position(), Some(moved));
    assert_eq!(state.altitude_msl_m(), None);
    assert_eq!(state.fix_age_ms(2000), Some(0));
}

#[test]
fn text_readings_have_no_time_so_the_fix_type_decides() {
    let text = |seq, fix: FixType| Reading {
        fix,
        unit_id: None,
        tow_ms: None,
        phase: None,
        position: fix.is_valid().then_some(PAD),
        ..reading(seq)
    };
    let mut state = FlightState::default();
    state.update(0, &text(1, FixType::None));
    assert_eq!((state.position(), state.fix_age_ms(0)), (None, None));
    state.update(2000, &text(2, FixType::Fix3D));
    state.update(4000, &text(3, FixType::None));
    state.update(6000, &text(4, FixType::DeadReckoning));
    assert_eq!(state.fix_age_ms(6000), Some(4000));
    assert_eq!(state.position(), Some(PAD));
}

#[test]
fn another_teams_tracker_changes_nothing() {
    let stranger = Reading {
        unit_id: Some(9),
        position: Some(Position { lat: 1.0, lon: 2.0 }),
        ..reading(4000)
    };
    // Our unit may be configured, or simply the first one heard.
    for unit_id in [Some(7), None] {
        let mut state = FlightState::new(StateConfig {
            unit_id,
            ..StateConfig::default()
        });
        state.update(0, &reading(1));
        let before = state.clone();
        assert_eq!(state.update(9000, &stranger), Update::OtherUnit);
        assert_eq!(state.other_unit(), 1);
        assert_eq!(state.packet_age_ms(9000), Some(9000));
        assert_eq!(state.latest(), before.latest());
        assert_eq!(state.position(), before.position());
        assert_eq!(state.loss(), before.loss());
        assert_eq!(state.config().unit_id, unit_id);
    }
    let mut state = FlightState::new(StateConfig {
        unit_id: Some(7),
        ..StateConfig::default()
    });
    assert_eq!(state.update(0, &stranger), Update::OtherUnit);
    assert_eq!(state.position(), None);
}

#[test]
fn height_above_ground_and_distance_need_the_site() {
    let mut state = FlightState::default();
    state.update(0, &reading(1));
    assert_eq!(state.altitude_agl_m(), None);
    assert_eq!(state.from_tripod(), None);

    let mut state = FlightState::new(StateConfig {
        tripod: Some(Position {
            lat: PAD.lat - 0.01,
            ..PAD
        }),
        site_elevation_m: Some(295.0),
        ..StateConfig::default()
    });
    state.update(0, &reading(1));
    assert_eq!(state.altitude_agl_m(), Some(5.0));
    let (distance, bearing) = state.from_tripod().unwrap();
    assert!((distance - 1111.95).abs() < 0.01, "{distance}");
    assert!(bearing.abs() < 0.001, "due north, not {bearing}");
}

#[test]
fn the_pad_average_uses_only_recent_3d_fixes_on_the_pad() {
    let mut state = FlightState::default();
    assert!(!state.set_tripod_from_pad());

    let mut seq = 0;
    let mut add = |state: &mut FlightState, lat, altitude, fix, phase| {
        seq += 1;
        let reading = Reading {
            position: Some(Position { lat, ..PAD }),
            alt_msl_m: Some(altitude),
            fix,
            phase: Some(phase),
            ..reading(seq)
        };
        state.update(0, &reading);
    };
    // Carried from the tent to the pad: the tent must be forgotten.
    for _ in 0..50 {
        add(&mut state, 40.0, 100.0, FixType::Fix3D, Phase::Pad);
    }
    for i in 0..30 {
        let (lat, altitude) = if i % 2 == 0 {
            (48.0, 290.0)
        } else {
            (48.2, 300.0)
        };
        add(&mut state, lat, altitude, FixType::Fix3D, Phase::Pad);
    }
    add(&mut state, 60.0, 0.0, FixType::Fix2D, Phase::Pad);
    add(&mut state, 70.0, 3000.0, FixType::Fix3D, Phase::Coast);

    assert!(state.set_tripod_from_pad());
    let tripod = state.config().tripod.unwrap();
    assert!((tripod.lat - 48.1).abs() < 1e-9, "{tripod:?}");
    assert!((tripod.lon - PAD.lon).abs() < 1e-9);
    assert_eq!(state.config().site_elevation_m, Some(295.0));
}

#[test]
fn binary_packets_convert_to_everyday_units() {
    let packet = FlightPacket {
        unit_id: 7,
        seq: 42,
        tow_ms: Some(318_245_000),
        lat_e7: 484_758_000,
        lon_e7: -813_305_000,
        alt_m: 1250,
        descent_cms: 1830,
        fix: FixType::Fix3D,
        sats: 14,
        battery_mv: 3912,
        phase: Phase::Descent,
    };
    let convert = |packet| {
        Reading::from(&Telemetry {
            packet,
            rssi_dbm: -97,
            snr_qdb: -10,
        })
    };
    assert_eq!(
        convert(packet),
        Reading {
            seq: 42,
            fix: FixType::Fix3D,
            sats: 14,
            position: Some(PAD),
            alt_msl_m: Some(1250.0),
            rssi_dbm: -97.0,
            snr_db: -2.5,
            unit_id: Some(7),
            tow_ms: Some(318_245_000),
            descent: Some(DescentRate::Exact(18.3)),
            battery_v: Some(3.912),
            phase: Some(Phase::Descent),
        }
    );
    let descent = |descent_cms| {
        convert(FlightPacket {
            descent_cms,
            ..packet
        })
        .descent
    };
    assert_eq!(descent(i16::MAX), Some(DescentRate::AtLeast(327.67)));
    assert_eq!(descent(i16::MIN), Some(DescentRate::AtLeast(-327.68)));

    // Zeros sent before the first fix are not measurements.
    let never = convert(FlightPacket {
        tow_ms: None,
        lat_e7: 0,
        lon_e7: 0,
        alt_m: 0,
        ..packet
    });
    assert_eq!(
        (never.position, never.alt_msl_m, never.descent),
        (None, None, None)
    );
    assert_eq!(never.battery_v, Some(3.912));
}

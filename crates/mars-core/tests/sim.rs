#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::frame::FrameDecoder;
use mars_core::packet::{FixType, FlightPacket, Message, Phase};
use mars_core::sim::{SimConfig, SimFlight, simulate};

const CONFIG: SimConfig = SimConfig {
    seed: 1,
    loss: 0.0,
    noise_m: 0.0,
    wind_ms: 6.0,
};

fn fly(config: SimConfig) -> SimFlight {
    simulate(&config).unwrap()
}

fn packets(config: SimConfig) -> Vec<FlightPacket> {
    fly(config).received.iter().map(|t| t.packet).collect()
}

#[test]
fn the_bytes_decode_to_the_packets_sent() {
    for seed in 0..20 {
        let flight = fly(SimConfig {
            seed,
            loss: 0.2,
            noise_m: 3.0,
            ..CONFIG
        });
        let mut decoder = FrameDecoder::new();
        let decoded: Vec<_> = flight
            .chunks
            .iter()
            .flat_map(|c| decoder.push(&c.bytes))
            .collect();
        let expected: Vec<_> = flight
            .received
            .iter()
            .map(|t| Ok(Message::Telemetry(*t)))
            .collect();
        assert_eq!(decoded, expected);
        assert!(flight.chunks.is_sorted_by_key(|c| c.ms_since_start));
    }
}

#[test]
fn the_seed_decides_the_flight() {
    let noisy = SimConfig {
        loss: 0.1,
        noise_m: 3.0,
        ..CONFIG
    };
    assert_eq!(fly(noisy), fly(noisy));
    assert_ne!(fly(noisy), fly(SimConfig { seed: 2, ..noisy }));
}

#[test]
fn the_flight_goes_through_every_phase_in_order() {
    let packets = packets(CONFIG);
    let mut phases: Vec<Phase> = packets.iter().map(|p| p.phase).collect();
    phases.dedup();
    assert_eq!(
        phases,
        [
            Phase::Pad,
            Phase::Boost,
            Phase::Coast,
            Phase::Descent,
            Phase::Landed
        ]
    );
    let top = packets.iter().map(|p| p.alt_m).max().unwrap();
    assert!((2000..5000).contains(&top), "apogee {top} m");
    let last = packets.last().unwrap();
    assert_eq!((last.alt_m, last.descent_cms.abs() < 100), (295, true));
}

#[test]
fn both_parachute_stages_have_the_right_speed() {
    let packets = packets(CONFIG);
    let rate_between = |low: i16, high: i16| -> Vec<f64> {
        packets
            .iter()
            .filter(|p| p.phase == Phase::Descent && (low..high).contains(&(p.alt_m - 295)))
            .map(|p| f64::from(p.descent_cms) / 100.0)
            .collect()
    };
    let drogue = rate_between(350, 2000);
    let main = rate_between(20, 270);
    assert!(drogue.len() > 20 && main.len() > 10);
    assert!(drogue.iter().all(|r| (r - 25.0).abs() < 0.6), "{drogue:?}");
    assert!(main.iter().all(|r| (r - 6.0).abs() < 0.6), "{main:?}");
}

/// The reported descent rate must agree with the reported altitudes.
#[test]
fn descent_rate_is_positive_down() {
    let packets = packets(CONFIG);
    let falling: Vec<_> = packets
        .windows(2)
        // Across touchdown the altitude drops, but the rocket is at rest.
        .filter(|w| w[0].alt_m - w[1].alt_m > 5 && w[1].phase != Phase::Landed)
        .collect();
    assert!(falling.len() > 30);
    assert!(falling.iter().all(|w| w[1].descent_cms > 0));
    assert!(
        packets
            .iter()
            .any(|p| p.phase == Phase::Coast && p.fix == FixType::Fix3D && p.descent_cms < 0)
    );
}

#[test]
fn before_the_first_fix_there_is_no_gnss_time() {
    let packets = packets(CONFIG);
    assert_eq!(packets[0].tow_ms, None);
    assert_eq!(packets[0].fix, FixType::None);
    assert!(
        packets
            .iter()
            .filter(|p| p.tow_ms.is_none())
            .all(|p| p.fix == FixType::None && p.lat_e7 == 0 && p.lon_e7 == 0)
    );
}

#[test]
fn the_dropout_repeats_the_last_fix() {
    let packets = packets(SimConfig {
        noise_m: 3.0,
        ..CONFIG
    });
    let first_lost = packets
        .iter()
        .position(|p| p.fix == FixType::None && p.tow_ms.is_some())
        .unwrap();
    let held = &packets[first_lost - 1];
    let lost: Vec<_> = packets[first_lost..]
        .iter()
        .take_while(|p| p.fix == FixType::None)
        .collect();
    assert!(lost.iter().any(|p| p.phase == Phase::Boost));
    assert!(lost.iter().any(|p| p.phase == Phase::Coast));
    for p in lost {
        assert_eq!(
            (p.tow_ms, p.lat_e7, p.lon_e7, p.alt_m),
            (held.tow_ms, held.lat_e7, held.lon_e7, held.alt_m)
        );
    }
}

#[test]
fn loss_removes_packets_but_changes_nothing_else() {
    let all = fly(CONFIG);
    assert_eq!(all.received.len(), all.sent);

    // Over 100 flights the loss should be close to what was asked for.
    let (mut sent, mut received) = (0, 0);
    for seed in 0..100 {
        let flight = fly(SimConfig {
            seed,
            loss: 0.3,
            ..CONFIG
        });
        sent += flight.sent;
        received += flight.received.len();
    }
    let loss = 1.0 - received as f64 / sent as f64;
    assert!((loss - 0.3).abs() < 0.02, "loss {loss}");

    let some = fly(SimConfig {
        loss: 0.3,
        ..CONFIG
    });
    assert_eq!(some.sent, all.sent);
    for t in &some.received {
        assert_eq!(t, &all.received[usize::from(t.packet.seq)]);
    }

    let none = fly(SimConfig {
        loss: 1.0,
        ..CONFIG
    });
    assert!(none.received.is_empty() && none.chunks.is_empty());
}

#[test]
fn position_noise_has_the_requested_size() {
    let noise_m = 4.0;
    let (mut sum, mut count) = (0.0, 0.0);
    for seed in 0..50 {
        let clean = packets(SimConfig { seed, ..CONFIG });
        let noisy = packets(SimConfig {
            seed,
            noise_m,
            ..CONFIG
        });
        for (c, n) in clean.iter().zip(&noisy) {
            if n.fix == FixType::Fix3D {
                // One degree of latitude is about 111.2 km.
                let north = f64::from(n.lat_e7 - c.lat_e7) * 1e-7 * 111_195.0;
                sum += north * north;
                count += 1.0;
            }
        }
    }
    let deviation = f64::sqrt(sum / count);
    assert!((deviation - noise_m).abs() < 0.2, "{deviation}");
}

#[test]
fn wind_carries_the_rocket() {
    let drift = |wind_ms| {
        let packets = packets(SimConfig { wind_ms, ..CONFIG });
        let descent: Vec<_> = packets
            .iter()
            .filter(|p| p.phase == Phase::Descent)
            .collect();
        let (first, last) = (descent[5], descent[descent.len() - 1]);
        let north = f64::from(last.lat_e7 - first.lat_e7) * 1e-7 * 111_195.0;
        let east = f64::from(last.lon_e7 - first.lon_e7) * 1e-7 * 111_195.0 * 0.6629;
        north.hypot(east)
    };
    assert!(drift(0.0) < 50.0, "{}", drift(0.0));
    // More than 100 s of descent in at least 6 m/s of wind.
    assert!(drift(6.0) > 600.0, "{}", drift(6.0));
}

#[test]
fn impossible_settings_are_refused() {
    for bad in [-0.1, 1.1, f64::NAN] {
        assert!(
            simulate(&SimConfig {
                loss: bad,
                ..CONFIG
            })
            .is_err()
        );
    }
    for bad in [-1.0, f64::INFINITY, f64::NAN] {
        assert!(
            simulate(&SimConfig {
                noise_m: bad,
                ..CONFIG
            })
            .is_err()
        );
        assert!(
            simulate(&SimConfig {
                wind_ms: bad,
                ..CONFIG
            })
            .is_err()
        );
    }
}

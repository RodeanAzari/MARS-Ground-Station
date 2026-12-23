#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::estimator::{LandingConfig, MainParachute, Method};
use mars_core::export::{Report, TrueLanding, analyse};
use mars_core::frame::encode;
use mars_core::geo::{Position, offset};
use mars_core::packet::{FixType, FlightPacket, Message, Phase, Telemetry};
use mars_core::rawlog::{Log, LogHeader, LogRecord, StreamFormat};
use mars_core::sim::{SimConfig, simulate};
use mars_core::state::StateConfig;

fn analyse_records(format: StreamFormat, records: Vec<LogRecord>, config: StateConfig) -> Report {
    let header = LogHeader {
        start_unix_ms: 1_797_949_805_000,
        format,
    };
    let log = Log {
        header: Some(header),
        records,
        damaged_at: None,
    };
    analyse(&log, header, config, None)
}

fn packet(seq: u16, phase: Phase) -> FlightPacket {
    FlightPacket {
        unit_id: 7,
        seq,
        tow_ms: Some(1000 + u32::from(seq)),
        lat_e7: 484_700_000,
        lon_e7: -813_300_000,
        alt_m: 300,
        descent_cms: 0,
        fix: FixType::Fix3D,
        sats: 10,
        battery_mv: 4000,
        phase,
    }
}

/// One packet every 2 s, all in the binary format.
fn records(packets: &[FlightPacket]) -> Vec<LogRecord> {
    packets
        .iter()
        .enumerate()
        .map(|(i, packet)| LogRecord {
            ms_since_start: i as u32 * 2000,
            bytes: encode(&Message::Telemetry(Telemetry {
                packet: *packet,
                rssi_dbm: -80,
                snr_qdb: 20,
            })),
        })
        .collect()
}

fn export(packets: &[FlightPacket], config: StateConfig) -> Report {
    analyse_records(StreamFormat::Binary, records(packets), config)
}

/// CSV cells by column name.
fn cells(report: &Report) -> Vec<std::collections::HashMap<String, String>> {
    let data = report.csv().unwrap();
    csv::Reader::from_reader(&data[..])
        .deserialize()
        .map(|row| row.unwrap())
        .collect()
}

#[test]
fn a_simulated_flight_is_exported_completely() {
    let flight = simulate(&SimConfig {
        seed: 4,
        loss: 0.2,
        noise_m: 0.0,
        wind_ms: 6.0,
    })
    .unwrap();
    let records = flight
        .chunks
        .iter()
        .map(|c| LogRecord {
            ms_since_start: c.ms_since_start,
            bytes: c.bytes.clone(),
        })
        .collect();
    let report = analyse_records(StreamFormat::Binary, records, StateConfig::default());
    let summary = &report.summary;

    assert_eq!(report.rows.len(), flight.received.len());
    for (row, sent) in report.rows.iter().zip(&flight.received) {
        assert_eq!(row.seq, sent.packet.seq);
        assert_eq!(row.rssi_dbm, f64::from(sent.rssi_dbm));
        assert_eq!(row.snr_db, f64::from(sent.snr_qdb) / 4.0);
        assert_eq!(
            row.battery_v,
            Some(f64::from(sent.packet.battery_mv) / 1000.0)
        );
    }
    let first = flight.received[0].packet.seq;
    let last = flight.received.last().unwrap().packet;
    let expected = u64::from(last.seq - first) + 1;
    assert_eq!(summary.packets_received + summary.packets_lost, expected);
    let by_phase: u64 = summary.loss_by_phase.iter().map(|p| p.lost).sum();
    assert_eq!(by_phase, summary.packets_lost);
    let top = flight
        .received
        .iter()
        .map(|t| t.packet.alt_m)
        .max()
        .unwrap();
    assert_eq!(summary.max_altitude_msl_m, Some(f64::from(top)));
    assert_eq!(summary.max_altitude_agl_m, Some(f64::from(top) - 295.0));
    assert_eq!(
        summary.min_battery_v,
        Some(f64::from(last.battery_mv) / 1000.0)
    );
    assert_eq!(summary.decode.errors(), 0);
    let site = summary.site.as_ref().unwrap();
    assert_eq!(site.source, "pad average");
    assert!((site.tripod_lat - 48.4758).abs() < 1e-6);
    // Straight overhead the ground distance is small but the radio's is not.
    assert!(summary.max_slant_range_m.unwrap() > 3000.0);
    assert!(summary.max_ground_distance_m.unwrap() < 2500.0);

    for (name, svg) in report.plots().unwrap() {
        let svg = svg.unwrap_or_else(|| panic!("{name} is missing"));
        assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
    }
}

#[test]
fn missing_values_are_empty_cells() {
    let line = b"Radio OK\r\n\
        1,3,9,48.4700000,-81.3300000,300.0,RSSI=-57.00,SNR=9.50\r\n\
        3,0,0,0.0000000,0.0000000,0.0,RSSI=-58.00,SNR=9.25\r\n";
    let record = LogRecord {
        ms_since_start: 1500,
        bytes: line.to_vec(),
    };
    let report = analyse_records(StreamFormat::Text, vec![record], StateConfig::default());
    let rows = cells(&report);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["received_utc"], "2026-12-22T14:30:06.500Z");
    assert_eq!(
        (&*rows[0]["lat"], &*rows[0]["alt_msl_m"]),
        ("48.47", "300.0")
    );
    for name in [
        "battery_v",
        "descent_ms",
        "tow_ms",
        "unit_id",
        "phase",
        "slant_range_m",
    ] {
        assert_eq!(rows[0][name], "", "{name}");
    }
    for name in ["lat", "lon", "alt_msl_m", "ground_distance_m"] {
        assert_eq!(rows[1][name], "", "{name}");
    }
    assert_eq!(rows[1]["lost_before"], "1");
    // Text has no phase, so nothing shows where the pad was.
    assert_eq!(report.summary.site, None);
    assert_eq!(report.summary.loss_by_phase[0].phase, "not sent");
    let missing: Vec<_> = report
        .plots()
        .unwrap()
        .into_iter()
        .filter(|(_, svg)| svg.is_none())
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        missing,
        [
            "descent_rate.svg",
            "battery.svg",
            "rssi_distance.svg",
            "snr_distance.svg"
        ]
    );
}

#[test]
fn totals_survive_a_restart_of_the_tracker() {
    let packets = [
        packet(100, Phase::Pad),
        packet(103, Phase::Pad),
        packet(103, Phase::Pad),
        packet(0, Phase::Descent),
        packet(2, Phase::Descent),
    ];
    let report = export(&packets, StateConfig::default());
    let status: Vec<_> = report.rows.iter().map(|r| r.status).collect();
    assert_eq!(
        status,
        ["accepted", "accepted", "duplicate", "restarted", "accepted"]
    );
    let summary = &report.summary;
    assert_eq!((summary.packets_received, summary.packets_lost), (4, 3));
    assert_eq!((summary.duplicates, summary.tracker_restarts), (1, 1));
    let phases: Vec<_> = summary
        .loss_by_phase
        .iter()
        .map(|p| (p.phase, p.received, p.lost))
        .collect();
    assert_eq!(phases, [("pad", 2, 2), ("descent", 2, 1)]);
    assert_eq!(summary.duration_s, Some(8.0));
}

#[test]
fn values_repeated_without_a_fix_do_not_count_as_measured() {
    let config = StateConfig {
        tripod: Some(Position {
            lat: 48.46,
            lon: -81.33,
        }),
        site_elevation_m: Some(200.0),
        ..StateConfig::default()
    };
    let held = FlightPacket {
        fix: FixType::None,
        alt_m: 9000,
        ..packet(2, Phase::Coast)
    };
    let report = export(&[packet(1, Phase::Pad), held], config);
    let rows = cells(&report);
    assert_eq!(rows[0]["ground_distance_m"], "1111.9");
    assert_eq!(rows[0]["alt_agl_m"], "100.0");
    assert_eq!(rows[0]["slant_range_m"], "1116.4");
    // The packet is in the table as sent, but nothing is derived from it.
    assert_eq!(rows[1]["alt_msl_m"], "9000.0");
    for name in [
        "ground_distance_m",
        "slant_range_m",
        "alt_agl_m",
        "bearing_deg",
    ] {
        assert_eq!(rows[1][name], "", "{name}");
    }
    assert_eq!(report.summary.max_altitude_msl_m, Some(300.0));
    assert_eq!(report.summary.site.unwrap().source, "config");
}

#[test]
fn other_units_are_listed_but_never_counted() {
    let stranger = FlightPacket {
        unit_id: 9,
        alt_m: 9999,
        battery_mv: 1,
        ..packet(50, Phase::Descent)
    };
    let config = StateConfig {
        unit_id: Some(7),
        ..StateConfig::default()
    };
    let report = export(&[stranger, packet(1, Phase::Pad), stranger], config);
    assert_eq!(report.rows.len(), 3);
    assert_eq!(cells(&report)[2]["ground_distance_m"], "");
    let summary = &report.summary;
    assert_eq!(summary.packets_received, 1);
    assert_eq!(summary.packets_from_other_units, 2);
    assert_eq!(summary.max_altitude_msl_m, Some(300.0));
    assert_eq!(summary.min_battery_v, Some(4.0));
}

#[test]
fn an_empty_log_gives_an_empty_report() {
    let report = export(&[], StateConfig::default());
    assert_eq!(report.summary.packets_received, 0);
    assert_eq!(report.summary.loss_percent, None);
    assert!(
        report
            .json()
            .unwrap()
            .contains("\"max_altitude_msl_m\": null")
    );
    assert!(report.plots().unwrap().iter().all(|(_, svg)| svg.is_none()));
    report.csv().unwrap();
}

fn check_landing(cut_at_ms: u32, east_m: f64) -> Report {
    let flight = simulate(&SimConfig {
        seed: 4,
        loss: 0.1,
        noise_m: 3.0,
        wind_ms: 4.0,
    })
    .unwrap();
    let header = LogHeader {
        start_unix_ms: 0,
        format: StreamFormat::Binary,
    };
    let log = Log {
        header: Some(header),
        records: flight
            .chunks
            .into_iter()
            .filter(|c| c.ms_since_start < cut_at_ms)
            .map(|c| LogRecord {
                ms_since_start: c.ms_since_start,
                bytes: c.bytes,
            })
            .collect(),
        damaged_at: None,
    };
    let landing = TrueLanding {
        position: offset(flight.landing, east_m, 0.0),
        config: LandingConfig {
            method: Method::LineFit,
            main: Some(MainParachute {
                deploy_agl_m: 300.0,
                descent_rate_ms: 6.0,
            }),
        },
    };
    analyse(&log, header, StateConfig::default(), Some(landing))
}

#[test]
fn the_landing_prediction_is_compared_with_the_true_point() {
    let report = check_landing(u32::MAX, 0.0);
    let landing = report.summary.landing.as_ref().unwrap();
    let landed_s = landing.landed_s.unwrap();
    let before: Vec<_> = landing
        .predictions
        .iter()
        .map(|p| p.seconds_before_landing)
        .collect();
    assert_eq!(before, [Some(60), Some(30), Some(10), None]);
    for p in &landing.predictions {
        // Only what was known at that time, but not much older.
        let limit = landed_s - f64::from(p.seconds_before_landing.unwrap_or(0));
        assert!(p.made_s <= limit && p.made_s > limit - 15.0, "{p:?}");
        assert!(p.inside_area && p.error_m < p.radius_m, "{p:?}");
    }
    assert!(landing.predictions[3].error_m < 20.0);
    assert!(
        report
            .json()
            .unwrap()
            .contains("\"seconds_before_landing\": 60")
    );

    // Found 5 km further east than predicted.
    let wrong = check_landing(u32::MAX, 5000.0);
    for p in wrong.summary.landing.unwrap().predictions {
        assert!(
            !p.inside_area && (p.error_m - 5000.0).abs() < 400.0,
            "{p:?}"
        );
    }
}

#[test]
fn without_a_landed_packet_only_the_last_prediction_is_judged() {
    let landing = check_landing(150_000, 0.0).summary.landing.unwrap();
    assert_eq!(landing.landed_s, None);
    assert_eq!(landing.predictions.len(), 1);
    assert_eq!(landing.predictions[0].seconds_before_landing, None);
    // The log ends before the descent.
    let landing = check_landing(60_000, 0.0).summary.landing.unwrap();
    assert!(landing.predictions.is_empty());
}

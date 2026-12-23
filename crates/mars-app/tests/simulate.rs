//! Runs the real program and checks the log it leaves behind.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::frame::FrameDecoder;
use mars_core::packet::Message;
use mars_core::rawlog::{Log, StreamFormat};
use mars_core::sim::{SimConfig, simulate};
use std::process::Command;

#[test]
fn simulate_writes_a_log_that_decodes_to_the_same_packets() {
    let folder = std::env::temp_dir().join(format!("mars-simulate-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mars"))
        .args([
            "simulate", "--speed", "max", "--seed", "5", "--loss", "0.2", "--noise", "4", "--wind",
            "3",
        ])
        .current_dir(&folder)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let logs: Vec<_> = std::fs::read_dir(folder.join("logs-simulation"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(logs.len(), 1);
    let log = Log::open(&logs[0]).unwrap();
    assert_eq!(log.damaged_at, None);
    assert_eq!(log.header.unwrap().format, StreamFormat::Binary);

    let flight = simulate(&SimConfig {
        seed: 5,
        loss: 0.2,
        noise_m: 4.0,
        wind_ms: 3.0,
    })
    .unwrap();
    let mut decoder = FrameDecoder::new();
    let decoded: Vec<_> = log
        .records
        .iter()
        .flat_map(|r| decoder.push(&r.bytes))
        .collect();
    let expected: Vec<_> = flight
        .received
        .iter()
        .map(|t| Ok(Message::Telemetry(*t)))
        .collect();
    assert_eq!(decoded, expected);
    let times: Vec<_> = log.records.iter().map(|r| r.ms_since_start).collect();
    let sent_times: Vec<_> = flight.chunks.iter().map(|c| c.ms_since_start).collect();
    assert_eq!(times, sent_times);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn bad_arguments_fail_with_a_message() {
    let output = Command::new(env!("CARGO_BIN_EXE_mars"))
        .args(["simulate", "--loss", "2"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("loss must be between 0 and 1"));
}

#[test]
fn the_benchmark_prints_both_methods() {
    let output = Command::new(env!("CARGO_BIN_EXE_mars"))
        .args(["bench-estimator", "--runs", "2"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let shown = String::from_utf8(output.stdout).unwrap();
    assert!(shown.contains("SIMULATION RESULTS, 2 flights"), "{shown}");
    // Three times before landing, with and without the main parachute.
    assert_eq!(shown.matches("line fit").count(), 6, "{shown}");
    assert_eq!(shown.matches("Kalman").count(), 6, "{shown}");
}

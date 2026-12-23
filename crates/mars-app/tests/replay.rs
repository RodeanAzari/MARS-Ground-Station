//! Runs the real program on recorded logs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::rawlog::{LogWriter, StreamFormat};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

fn temp_folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mars-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn mars(folder: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mars"))
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn text_log(folder: &Path) -> PathBuf {
    let (mut log, path) = LogWriter::create(folder, 0, StreamFormat::Text).unwrap();
    log.write(100, b"Radio OK\r\n").unwrap();
    log.write(
        1000,
        b"1,3,14,48.4758000,-81.3305000,1250.0,RSSI=-57.00,SNR=9.50\r\n",
    )
    .unwrap();
    log.write(
        3000,
        b"2,0,0,0.0000000,0.0000000,0.0,RSSI=-58.00,SNR=9.50\r\n",
    )
    .unwrap();
    path
}

#[test]
fn replay_ends_with_the_same_summary_as_the_simulation() {
    let folder = temp_folder("replay-same");
    // The simulator knows its own parachutes. A replay needs them from here.
    let mars_toml = "[tracker]\nmain_deploy_agl_m = 300\nmain_descent_rate_ms = 6\n";
    std::fs::write(folder.join("mars.toml"), mars_toml).unwrap();
    let simulated = stdout(&mars(
        &folder,
        &["simulate", "--seed", "3", "--speed", "max"],
    ));
    let log = std::fs::read_dir(folder.join("logs-simulation"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let replayed = stdout(&mars(
        &folder,
        &["replay", log.to_str().unwrap(), "--speed", "max"],
    ));
    assert!(replayed.starts_with("REPLAY"));
    let summary = |text: &str| text[text.find("packets decoded").unwrap()..].to_owned();
    assert_eq!(summary(&replayed), summary(&simulated));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_text_log_is_recognised_and_missing_values_are_dashes() {
    let folder = temp_folder("replay-text");
    let path = text_log(&folder);
    let out = stdout(&mars(
        &folder,
        &["replay", path.to_str().unwrap(), "--speed", "max"],
    ));
    assert!(out.contains("receiver: Radio OK"), "{out}");
    let line = |seq: &str| out.lines().find(|l| l.contains(seq)).unwrap().to_owned();
    assert!(line("seq 1").contains("descent -- "), "{out}");
    // Without a fix the last position stays, with its age.
    assert!(line("seq 2").contains("NO FIX"), "{out}");
    assert!(line("seq 2").contains("48.4758000, -81.3305000"), "{out}");
    assert!(line("seq 2").contains("fix age 2.0 s"), "{out}");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn replay_waits_for_the_recorded_times() {
    let folder = temp_folder("replay-speed");
    let path = text_log(&folder);
    let start = Instant::now();
    stdout(&mars(
        &folder,
        &["replay", path.to_str().unwrap(), "--speed", "5"],
    ));
    // The last record is at 3 s.
    assert!(start.elapsed().as_secs_f64() >= 0.6);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn damaged_and_wrong_files_are_explained() {
    let folder = temp_folder("replay-damaged");
    let path = text_log(&folder);
    let data = std::fs::read(&path).unwrap();
    let name = folder.join("cut.marslog");
    let replay = |bytes: &[u8]| {
        std::fs::write(&name, bytes).unwrap();
        mars(
            &folder,
            &["replay", name.to_str().unwrap(), "--speed", "max"],
        )
    };
    let error = |output: &Output| String::from_utf8_lossy(&output.stderr).into_owned();

    let cut = replay(&data[..data.len() - 1]);
    assert!(stdout(&cut).contains("packets decoded    1"));
    assert!(error(&cut).contains("WARNING"));

    let empty = replay(&[]);
    assert!(!empty.status.success());
    assert!(error(&empty).contains("cut off before any data"));

    let other = replay(b"not a log at all");
    assert!(!other.status.success());
    assert!(error(&other).contains("not a MARS log"));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_mistake_in_the_config_stops_the_program_with_a_reason() {
    let folder = temp_folder("bad-config");
    std::fs::write(folder.join("mars.toml"), "[tracker]\nunitid = 7\n").unwrap();
    let output = mars(&folder, &["simulate", "--speed", "max"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("mars.toml") && error.contains("unitid"),
        "{error}"
    );
    std::fs::remove_dir_all(&folder).unwrap();
}

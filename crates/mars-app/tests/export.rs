//! Runs the real program: simulate, then export the log it wrote.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;

#[test]
fn a_simulated_flight_leaves_a_map_and_can_be_exported() {
    let folder = std::env::temp_dir().join(format!("mars-export-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mars = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mars"))
            .args(args)
            .current_dir(&folder)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    mars(&["simulate", "--speed", "max"]);
    let map = std::fs::read_to_string(folder.join("map-simulation/live.kml")).unwrap();
    assert!(map.contains("SIMULATION, NOT LIVE") && map.contains("Track"));
    assert!(folder.join("map-simulation/open_me.kml").exists());

    let log = std::fs::read_dir(folder.join("logs-simulation"))
        .unwrap()
        .next();
    let log = log.unwrap().unwrap().path();
    let shown = mars(&["export", log.to_str().unwrap(), "--out", "report/today"]);
    assert!(shown.contains("126 packets received, 16 lost"), "{shown}");
    for name in [
        "packets.csv",
        "summary.json",
        "altitude.svg",
        "descent_rate.svg",
        "battery.svg",
        "rssi_distance.svg",
        "snr_distance.svg",
        "ground_track.svg",
    ] {
        let size = std::fs::metadata(folder.join("report/today").join(name));
        assert!(size.unwrap().len() > 200, "{name}");
    }
    // A replay must not touch the maps of other sessions.
    mars(&["replay", log.to_str().unwrap(), "--speed", "max"]);
    assert!(folder.join("map-replay/live.kml").exists());
    assert!(!folder.join("map").exists());
    std::fs::remove_dir_all(&folder).unwrap();
}

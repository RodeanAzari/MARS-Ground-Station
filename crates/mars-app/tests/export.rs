//! Runs the real program: simulate, then export the log it wrote.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::sim::{SimConfig, simulate};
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
    let shown = mars(&["simulate", "--speed", "max"]);
    assert!(shown.contains("landing area"), "{shown}");
    assert!(!shown.contains("SINGLE-STAGE"), "{shown}");
    let map = std::fs::read_to_string(folder.join("map-simulation/live.kml")).unwrap();
    assert!(map.contains("SIMULATION, NOT LIVE") && map.contains("Track"));
    assert!(map.contains("Landing area"));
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

    // The defaults of `simulate`.
    let flight = simulate(&SimConfig {
        seed: 1,
        loss: 0.1,
        noise_m: 3.0,
        wind_ms: 6.0,
    });
    let place = flight.unwrap().landing;
    let place = format!("{},{}", place.lat, place.lon);
    let export = ["export", log.to_str().unwrap(), "--out", "report/today"];
    let with_landing = [&export[..], &["--landing", &place]].concat();
    let shown = mars(&with_landing);
    assert!(shown.contains("last landing prediction: "), "{shown}");
    assert!(shown.contains("SINGLE-STAGE"), "{shown}");
    let mars_toml = "[tracker]\nmain_deploy_agl_m = 300\nmain_descent_rate_ms = 6\n";
    std::fs::write(folder.join("mars.toml"), mars_toml).unwrap();
    let shown = mars(&with_landing);
    assert!(shown.contains("predicted 60 s before landing: "), "{shown}");
    assert!(!shown.contains("SINGLE-STAGE"), "{shown}");
    std::fs::remove_file(folder.join("mars.toml")).unwrap();

    // A replay must not touch the maps of other sessions.
    mars(&["replay", log.to_str().unwrap(), "--speed", "max"]);
    assert!(folder.join("map-replay/live.kml").exists());
    assert!(!folder.join("map").exists());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_bad_landing_point_is_refused() {
    for bad in ["48.4", "91,0", "0,181", "48.4,x", "nan,0", "1,2,3"] {
        let output = Command::new(env!("CARGO_BIN_EXE_mars"))
            .args(["export", "x.marslog", "--out", "x", "--landing", bad])
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("expected LAT,LON"), "{bad}: {error}");
    }
}

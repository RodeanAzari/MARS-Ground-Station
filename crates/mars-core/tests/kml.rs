#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::geo::Position;
use mars_core::kml;
use mars_core::packet::FixType;
use mars_core::reading::Reading;
use mars_core::state::{FlightState, StateConfig};

fn receive(state: &mut FlightState, seq: u16, lat: f64, altitude: f64, fix: FixType) {
    let reading = Reading {
        seq,
        fix,
        sats: 9,
        position: Some(Position { lat, lon: -81.3305 }),
        alt_msl_m: Some(altitude),
        rssi_dbm: -60.0,
        snr_db: 9.0,
        unit_id: Some(7),
        tow_ms: Some(u32::from(seq)),
        descent: None,
        battery_v: None,
        phase: None,
    };
    state.update(u32::from(seq) * 2000, &reading);
}

/// Every element is closed in the right order.
fn assert_well_formed(xml: &str) {
    let mut open = Vec::new();
    for tag in xml.split('<').skip(1).map(|t| t.split('>').next().unwrap()) {
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name), "in {xml}");
        } else if !tag.starts_with('?') && !tag.ends_with('/') {
            open.push(tag.split(' ').next().unwrap());
        }
    }
    assert!(open.is_empty());
}

#[test]
fn the_map_shows_track_rocket_and_tripod() {
    let mut state = FlightState::new(StateConfig {
        tripod: Some(Position {
            lat: 48.47,
            lon: -81.33,
        }),
        ..StateConfig::default()
    });
    let empty = kml::live("T", 0, &FlightState::default());
    assert_well_formed(&empty);
    assert!(!empty.contains("Placemark"));

    receive(&mut state, 1, 48.1, 300.0, FixType::Fix3D);
    let one = kml::live("T", 2000, &state);
    assert!(!one.contains("LineString"), "a line needs two points");
    receive(&mut state, 2, 48.2, 0.0, FixType::Fix2D);
    receive(&mut state, 3, 48.3, 1250.4, FixType::Fix3D);
    receive(&mut state, 4, 48.3, 1250.4, FixType::Fix3D);

    let text = kml::live("LIVE <COM5> & more", 9000, &state);
    assert_well_formed(&text);
    assert!(text.contains("LIVE &lt;COM5&gt; &amp; more"));
    // Longitude first. The 2D fix has no altitude, so it is left out.
    let track = "-81.3305000,48.1000000,300.0\n\
                 -81.3305000,48.3000000,1250.4\n\
                 -81.3305000,48.3000000,1250.4";
    assert!(text.contains(track), "{text}");
    assert!(text.contains("<coordinates>-81.3305000,48.3000000,1250.4</coordinates>"));
    assert!(text.contains("<coordinates>-81.3300000,48.4700000,0.0</coordinates>"));
    assert!(text.contains("Measured 8 s after the start"), "{text}");
}

#[test]
fn a_rocket_without_altitude_is_drawn_on_the_ground() {
    let mut state = FlightState::default();
    receive(&mut state, 1, 48.1, 0.0, FixType::Fix2D);
    let text = kml::live("T", 0, &state);
    assert!(text.contains("clampToGround") && text.contains("Altitude --."));
    assert!(!text.contains("absolute"));
}

#[test]
fn the_link_reloads_every_two_seconds() {
    assert_well_formed(kml::OPEN_ME);
    assert!(kml::OPEN_ME.contains("<href>live.kml</href>"));
    assert!(kml::OPEN_ME.contains("<refreshInterval>2</refreshInterval>"));
}

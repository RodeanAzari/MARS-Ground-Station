//! The live map for Google Earth.

use crate::geo::Position;
use crate::state::FlightState;
use std::fmt::Write;

/// Reloads `live.kml`, which has to be in the same folder, every 2 seconds.
/// Google Earth does not reload a file that is opened directly.
pub const OPEN_ME: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
<NetworkLink>
  <name>MARS live map</name>
  <Link>
    <href>live.kml</href>
    <refreshMode>onInterval</refreshMode>
    <refreshInterval>2</refreshInterval>
  </Link>
</NetworkLink>
</kml>
"#;

/// The track, the last known position and the tripod.
pub fn live(title: &str, now_ms: u32, state: &FlightState) -> String {
    let mut kml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
<Document>
  <name>{}</name>
  <Style id="track"><LineStyle><color>ff00ffff</color><width>3</width></LineStyle></Style>
"#,
        escape(title)
    );
    // A 2D fix has no altitude to draw it at.
    let track: Vec<String> = state
        .track()
        .iter()
        .filter_map(|p| Some(coordinates(p.position, Some(p.alt_msl_m?))))
        .collect();
    // KML requires at least two points in a line.
    if track.len() >= 2 {
        // Writing to a String cannot fail.
        let _ = write!(
            kml,
            "  <Placemark>
    <name>Track</name>
    <styleUrl>#track</styleUrl>
    <LineString>
      <altitudeMode>absolute</altitudeMode>
      <coordinates>
{}
      </coordinates>
    </LineString>
  </Placemark>
",
            track.join("\n")
        );
    }
    if let Some(position) = state.position() {
        let altitude = state.altitude_msl_m();
        let shown_altitude = altitude.map_or("--".to_owned(), |m| format!("{m:.0} m MSL"));
        // The file is not rewritten once packets stop, so an age would go
        // stale. Say when the position was measured instead.
        let measured = state.fix_age_ms(now_ms).map_or("--".to_owned(), |age| {
            format!("{} s", now_ms.saturating_sub(age) / 1000)
        });
        point(
            &mut kml,
            "Rocket, last known position",
            &format!(
                "Altitude {shown_altitude}. Measured {measured} after the start of the session."
            ),
            position,
            altitude,
        );
    }
    if let Some(tripod) = state.config().tripod {
        point(&mut kml, "Tripod", "", tripod, None);
    }
    kml.push_str("</Document>\n</kml>\n");
    kml
}

/// Without an altitude the point is placed on the ground.
fn point(kml: &mut String, name: &str, text: &str, position: Position, altitude: Option<f64>) {
    let mode = match altitude {
        Some(_) => "absolute",
        None => "clampToGround",
    };
    let _ = write!(
        kml,
        "  <Placemark>
    <name>{name}</name>
    <description>{text}</description>
    <Point>
      <altitudeMode>{mode}</altitudeMode>
      <coordinates>{}</coordinates>
    </Point>
  </Placemark>
",
        coordinates(position, altitude)
    );
}

/// KML order: longitude first.
fn coordinates(position: Position, altitude: Option<f64>) -> String {
    let Position { lat, lon } = position;
    format!("{lon:.7},{lat:.7},{:.1}", altitude.unwrap_or(0.0))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

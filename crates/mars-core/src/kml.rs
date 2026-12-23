//! The live map for Google Earth.

use crate::estimator::Landing;
use crate::geo::{Position, offset};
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

/// Corners of the polygon that stands for the landing circle.
const CORNERS: u32 = 36;

/// The track, the last known position, the tripod and the landing area.
pub fn live(title: &str, now_ms: u32, state: &FlightState, landing: Option<&Landing>) -> String {
    let mut kml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
<Document>
  <name>{}</name>
  <Style id="track"><LineStyle><color>ff00ffff</color><width>3</width></LineStyle></Style>
  <Style id="landing"><LineStyle><color>ff0080ff</color><width>3</width></LineStyle><PolyStyle><color>400080ff</color></PolyStyle></Style>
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
    if let Some(landing) = landing {
        landing_area(&mut kml, landing);
    }
    kml.push_str("</Document>\n</kml>\n");
    kml
}

fn landing_area(kml: &mut String, landing: &Landing) {
    // The last corner is the first one again, which closes the ring.
    let ring: Vec<String> = (0..=CORNERS)
        .map(|i| {
            let angle = f64::from(i % CORNERS) / f64::from(CORNERS) * std::f64::consts::TAU;
            let (north, east) = (angle.cos(), angle.sin());
            // KML wants the outer ring counterclockwise.
            let corner = offset(
                landing.center,
                -east * landing.radius_m,
                north * landing.radius_m,
            );
            coordinates(corner, None)
        })
        .collect();
    let warning = if landing.single_stage {
        " Single-stage estimate: the main parachute is not taken into account."
    } else {
        ""
    };
    let _ = write!(
        kml,
        "  <Placemark>
    <name>Landing area (95 %)</name>
    <description>Radius {:.0} m. Predicted {} s after the start of the session.{warning}</description>
    <styleUrl>#landing</styleUrl>
    <Polygon>
      <altitudeMode>clampToGround</altitudeMode>
      <outerBoundaryIs><LinearRing><coordinates>
{}
      </coordinates></LinearRing></outerBoundaryIs>
    </Polygon>
  </Placemark>
",
        landing.radius_m,
        landing.made_ms / 1000,
        ring.join("\n")
    );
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

//! Positions on the Earth, treated as a sphere.

pub const EARTH_RADIUS_M: f64 = 6_371_000.0;

/// Degrees, north and east positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
}

/// Great-circle distance in metres (haversine, accurate at short range).
pub fn distance_m(from: Position, to: Position) -> f64 {
    let (lat1, lat2) = (from.lat.to_radians(), to.lat.to_radians());
    let half_dlat = (lat2 - lat1) / 2.0;
    let half_dlon = (to.lon - from.lon).to_radians() / 2.0;
    let a = half_dlat.sin().powi(2) + lat1.cos() * lat2.cos() * half_dlon.sin().powi(2);
    2.0 * EARTH_RADIUS_M * a.sqrt().min(1.0).asin()
}

/// Direction to set out in, in degrees clockwise from true north, 0 to 360.
pub fn bearing_deg(from: Position, to: Position) -> f64 {
    let (lat1, lat2) = (from.lat.to_radians(), to.lat.to_radians());
    let dlon = (to.lon - from.lon).to_radians();
    let east = dlon.sin() * lat2.cos();
    let north = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    east.atan2(north).to_degrees().rem_euclid(360.0)
}

/// The point this many metres east and north of `origin`. For distances of a
/// few kilometres, where the Earth is flat enough.
pub fn offset(origin: Position, east_m: f64, north_m: f64) -> Position {
    let lat = origin.lat + (north_m / EARTH_RADIUS_M).to_degrees();
    let radius = EARTH_RADIUS_M * origin.lat.to_radians().cos();
    Position {
        lat,
        lon: origin.lon + (east_m / radius).to_degrees(),
    }
}

/// Metres east and north of `origin`: the reverse of [`offset`].
pub fn local(origin: Position, position: Position) -> (f64, f64) {
    let radius = EARTH_RADIUS_M * origin.lat.to_radians().cos();
    (
        (position.lon - origin.lon).to_radians() * radius,
        (position.lat - origin.lat).to_radians() * EARTH_RADIUS_M,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(lat: f64, lon: f64) -> Position {
        Position { lat, lon }
    }

    #[test]
    fn distances_known_from_geometry() {
        let quarter = EARTH_RADIUS_M * std::f64::consts::FRAC_PI_2;
        for (a, b, expected) in [
            (at(0.0, 0.0), at(0.0, 90.0), quarter),
            (at(0.0, 0.0), at(90.0, 0.0), quarter),
            (at(0.0, 0.0), at(0.0, 180.0), 2.0 * quarter),
            // The short way across the date line.
            (at(0.0, 179.0), at(0.0, -179.0), quarter / 45.0),
            (at(48.0, -81.0), at(48.0, -81.0), 0.0),
        ] {
            assert!((distance_m(a, b) - expected).abs() < 0.01);
            assert!((distance_m(b, a) - expected).abs() < 0.01);
        }
    }

    #[test]
    fn at_launch_site_latitude_a_degree_east_is_shorter() {
        // cos(60 deg) = 0.5: 0.02 deg east there is as far as 0.01 deg north.
        let site = at(60.0, -81.0);
        let north = distance_m(site, at(60.01, -81.0));
        let east = distance_m(site, at(60.0, -80.98));
        assert!((north - 1111.95).abs() < 0.01, "{north}");
        assert!((east - north).abs() < 0.01, "{east}");
    }

    #[test]
    fn bearings_go_clockwise_from_north() {
        let site = at(48.4758, -81.3305);
        for (to, expected) in [
            (at(48.4858, -81.3305), 0.0),
            (at(48.4758, -81.3205), 90.0),
            (at(48.4658, -81.3305), 180.0),
            (at(48.4758, -81.3405), 270.0),
        ] {
            let error = (bearing_deg(site, to) - expected + 180.0).rem_euclid(360.0) - 180.0;
            assert!(error.abs() < 0.01, "expected {expected}, off by {error}");
        }
    }

    #[test]
    fn local_metres_agree_with_the_great_circle() {
        let site = at(48.4758, -81.3305);
        for (east, north) in [(3000.0, 0.0), (0.0, -3000.0), (-1500.0, 2500.0)] {
            let point = offset(site, east, north);
            let error = distance_m(site, point) - f64::hypot(east, north);
            assert!(error.abs() < 1.0, "{error}");
            let bearing = f64::atan2(east, north).to_degrees().rem_euclid(360.0);
            assert!((bearing_deg(site, point) - bearing).abs() < 0.05);
            let (e, n) = local(site, point);
            assert!((e - east).abs() < 1e-6 && (n - north).abs() < 1e-6);
        }
    }
}

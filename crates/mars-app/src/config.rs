//! `mars.toml` in the folder the app is started from. Every value is optional.

use anyhow::{Context, Result, bail};
use mars_core::alarms::AlarmLimits;
use mars_core::geo::Position;
use mars_core::gonogo::Limits;
use mars_core::state::StateConfig;
use serde::Deserialize;

const FILE: &str = "mars.toml";

// A misspelled key must be an error: silently ignoring `unitid` would leave
// the app following whichever tracker it hears first.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    site: Site,
    tracker: Tracker,
    alarms: Alarms,
    gonogo: GoNoGo,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Site {
    tripod_lat: Option<f64>,
    tripod_lon: Option<f64>,
    elevation_m: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Tracker {
    unit_id: Option<u8>,
    // For the landing estimator, milestone 5.
    main_deploy_agl_m: Option<f64>,
    main_descent_rate_ms: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Alarms {
    packet_age_s: Option<f64>,
    battery_low_v: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct GoNoGo {
    min_sats: Option<u8>,
    max_fix_age_s: Option<f64>,
    max_packet_age_s: Option<f64>,
    max_loss_percent: Option<f64>,
    battery_min_v: Option<f64>,
    min_rssi_dbm: Option<f64>,
}

impl Config {
    /// A missing file is fine, an unreadable one is not.
    pub fn load() -> Result<Self> {
        match std::fs::read_to_string(FILE) {
            Ok(text) => Self::parse(&text).with_context(|| format!("mistake in {FILE}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {FILE}")),
        }
    }

    fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        config.state()?;
        let limits = config.alarm_limits();
        // An alarm with a limit of `nan` would never sound.
        if !(2.0..=3600.0).contains(&limits.packet_age_s) {
            bail!("packet_age_s must be between 2 and 3600");
        }
        if !(0.0..=100.0).contains(&limits.battery_low_v) {
            bail!("battery_low_v must be between 0 and 100");
        }
        Ok(config)
    }

    pub fn state(&self) -> Result<StateConfig> {
        let site = &self.site;
        let tripod = match (site.tripod_lat, site.tripod_lon) {
            (None, None) => None,
            (Some(lat), Some(lon)) => {
                if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                    bail!("tripod_lat must be within 90 and tripod_lon within 180 degrees");
                }
                Some(Position { lat, lon })
            }
            _ => bail!("tripod_lat and tripod_lon must be set together"),
        };
        if site.elevation_m.is_some_and(|m| !m.is_finite()) {
            bail!("elevation_m must be a number");
        }
        Ok(StateConfig {
            unit_id: self.tracker.unit_id,
            tripod,
            site_elevation_m: site.elevation_m,
        })
    }

    pub fn alarm_limits(&self) -> AlarmLimits {
        let default = AlarmLimits::default();
        AlarmLimits {
            packet_age_s: self.alarms.packet_age_s.unwrap_or(default.packet_age_s),
            battery_low_v: self.alarms.battery_low_v.unwrap_or(default.battery_low_v),
            ..default
        }
    }

    pub fn limits(&self) -> Limits {
        let set = &self.gonogo;
        let default = Limits::default();
        Limits {
            min_sats: set.min_sats.unwrap_or(default.min_sats),
            max_fix_age_s: set.max_fix_age_s.unwrap_or(default.max_fix_age_s),
            max_packet_age_s: set.max_packet_age_s.unwrap_or(default.max_packet_age_s),
            max_loss_percent: set.max_loss_percent.unwrap_or(default.max_loss_percent),
            battery_min_v: set.battery_min_v.unwrap_or(default.battery_min_v),
            min_rssi_dbm: set.min_rssi_dbm,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_gives_the_defaults() {
        let config = Config::parse("").unwrap();
        assert_eq!(config.state().unwrap(), StateConfig::default());
        assert_eq!(config.limits(), Limits::default());
        assert_eq!(config.alarm_limits(), AlarmLimits::default());
    }

    #[test]
    fn every_documented_value_is_used() {
        let config = Config::parse(
            "[site]\ntripod_lat = 48.5\ntripod_lon = -81.25\nelevation_m = 295\n\
             [tracker]\nunit_id = 7\nmain_deploy_agl_m = 300\nmain_descent_rate_ms = 6.5\n\
             [alarms]\npacket_age_s = 20\nbattery_low_v = 3.25\n\
             [gonogo]\nmin_sats = 8\nmax_fix_age_s = 1\nmax_packet_age_s = 2\n\
             max_loss_percent = 3\nbattery_min_v = 4.0\nmin_rssi_dbm = -100\n",
        )
        .unwrap();
        let state = config.state().unwrap();
        assert_eq!(state.unit_id, Some(7));
        assert_eq!(state.site_elevation_m, Some(295.0));
        assert_eq!(
            state.tripod,
            Some(Position {
                lat: 48.5,
                lon: -81.25
            })
        );
        let alarms = config.alarm_limits();
        assert_eq!((alarms.packet_age_s, alarms.battery_low_v), (20.0, 3.25));
        assert_eq!(
            config.limits(),
            Limits {
                min_sats: 8,
                max_fix_age_s: 1.0,
                max_packet_age_s: 2.0,
                max_loss_percent: 3.0,
                battery_min_v: 4.0,
                min_rssi_dbm: Some(-100.0),
            }
        );
    }

    #[test]
    fn mistakes_are_reported() {
        for bad in [
            "[tracker]\nunitid = 7",
            "[trackers]\nunit_id = 7",
            "[tracker]\nunit_id = 256",
            "[site]\ntripod_lat = 48.5",
            "[site]\ntripod_lat = 91\ntripod_lon = 0",
            "[site]\ntripod_lat = nan\ntripod_lon = 0",
            "[site]\nelevation_m = inf",
            "[alarms]\npacket_age_s = nan",
            "[alarms]\npacket_age_s = 0",
            "[alarms]\nbattery_low_v = nan",
            "not toml",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }
}

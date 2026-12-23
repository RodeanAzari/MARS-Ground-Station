//! Keeps the live map file up to date.

use mars_core::estimator::Landing;
use mars_core::kml;
use mars_core::state::{FlightState, StateConfig};
use std::fs;
use std::io;
use std::path::PathBuf;

pub struct LiveMap {
    folder: PathBuf,
    title: String,
    /// What the file on disk shows: packets so far and the site.
    written: Option<(u64, StateConfig)>,
    /// The last result we told the user about.
    reported: Option<Result<(), String>>,
}

impl LiveMap {
    pub fn new(folder: PathBuf, title: String) -> Self {
        Self {
            folder,
            title,
            written: None,
            reported: None,
        }
    }

    /// Writes the map if something changed. Returns a message for the user
    /// when writing starts to work or starts to fail.
    pub fn update(
        &mut self,
        now_ms: u32,
        state: &FlightState,
        landing: Option<&Landing>,
    ) -> Option<String> {
        // The landing area only changes when a packet arrives.
        let current = (state.packets(), *state.config());
        if self.written == Some(current) {
            return None;
        }
        let result = self
            .write(now_ms, state, landing)
            .map_err(|e| e.to_string());
        if result.is_ok() {
            self.written = Some(current);
        }
        if self.reported.as_ref() == Some(&result) {
            return None;
        }
        let message = match &result {
            Ok(()) => format!("map: open {}", self.folder.join("open_me.kml").display()),
            Err(error) => format!("MAP NOT WRITTEN, retrying: {error}"),
        };
        self.reported = Some(result);
        Some(message)
    }

    fn write(&self, now_ms: u32, state: &FlightState, landing: Option<&Landing>) -> io::Result<()> {
        if self.written.is_none() {
            fs::create_dir_all(&self.folder)?;
            fs::write(self.folder.join("open_me.kml"), kml::OPEN_ME)?;
        }
        // Renaming replaces the file in one step, so Google Earth never
        // reads half of it.
        let temporary = self.folder.join("live.kml.tmp");
        fs::write(&temporary, kml::live(&self.title, now_ms, state, landing))?;
        fs::rename(&temporary, self.folder.join("live.kml"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mars_core::geo::Position;
    use mars_core::packet::{FixType, Phase};
    use mars_core::reading::Reading;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn temp_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mars-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn receive(state: &mut FlightState, seq: u16) {
        let reading = Reading {
            seq,
            fix: FixType::Fix3D,
            sats: 9,
            position: Some(Position {
                lat: 48.0,
                lon: -81.0,
            }),
            alt_msl_m: Some(f64::from(seq)),
            rssi_dbm: -60.0,
            snr_db: 9.0,
            unit_id: Some(7),
            tow_ms: Some(u32::from(seq)),
            descent: None,
            battery_v: None,
            phase: Some(Phase::Pad),
        };
        state.update(0, &reading);
    }

    #[test]
    fn a_reader_never_sees_half_a_file() {
        let folder = temp_folder("map-atomic");
        let mut map = LiveMap::new(folder.clone(), "TEST".into());
        let mut state = FlightState::default();
        let message = map.update(0, &state, None);
        assert!(message.unwrap().contains("open_me.kml"));

        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut reads = 0;
                while !done.load(Ordering::Relaxed) {
                    // Windows can refuse access for a moment during the
                    // rename. Google Earth then tries again 2 s later.
                    if let Ok(text) = fs::read_to_string(folder.join("live.kml")) {
                        assert!(text.ends_with("</kml>\n"), "incomplete: {text}");
                        reads += 1;
                    }
                }
                reads
            });
            for seq in 0..300 {
                receive(&mut state, seq);
                map.update(0, &state, None);
            }
            done.store(true, Ordering::Relaxed);
            assert!(reader.join().unwrap() > 0);
        });
        // A refused rename is retried, so the end result is complete.
        map.update(0, &state, None);
        let text = fs::read_to_string(folder.join("live.kml")).unwrap();
        assert!(text.contains("-81.0000000,48.0000000,299.0"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn it_is_written_only_when_something_changed() {
        let folder = temp_folder("map-changes");
        let mut map = LiveMap::new(folder.clone(), "TEST".into());
        let mut state = FlightState::default();
        receive(&mut state, 1);
        map.update(0, &state, None);
        let file = folder.join("live.kml");
        fs::remove_file(&file).unwrap();
        map.update(0, &state, None);
        assert!(!file.exists(), "nothing changed");
        state.set_tripod_from_pad();
        map.update(0, &state, None);
        assert!(fs::read_to_string(&file).unwrap().contains("Tripod"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_failure_is_reported_once_and_retried() {
        let folder = temp_folder("map-blocked");
        fs::write(&folder, "in the way").unwrap();
        let mut map = LiveMap::new(folder.clone(), "TEST".into());
        let state = FlightState::default();
        assert!(map.update(0, &state, None).unwrap().contains("NOT WRITTEN"));
        assert_eq!(map.update(0, &state, None), None);
        fs::remove_file(&folder).unwrap();
        assert!(map.update(0, &state, None).unwrap().contains("open_me.kml"));
        assert!(folder.join("live.kml").exists());
        fs::remove_dir_all(&folder).unwrap();
    }
}

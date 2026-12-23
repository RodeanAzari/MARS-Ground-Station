//! The report: every packet as a table, a summary and plots.

use crate::bench::HORIZONS_S;
use crate::estimator::{Landing, LandingConfig, LandingPredictor, Method};
use crate::frame::DecodeCounts;
use crate::geo::{Position, distance_m};
use crate::packet::{FixType, Phase};
use crate::plots;
use crate::rawlog::{Log, LogHeader, StreamFormat, utc_text};
use crate::reading::{DescentRate, Reading};
use crate::session::{Event, Session};
use crate::state::{FlightState, StateConfig, Update};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("cannot write the table: {0}")]
    Csv(#[from] csv::Error),
    #[error("cannot write the summary: {0}")]
    Json(#[from] serde_json::Error),
    #[error("cannot draw a plot: {0}")]
    Plot(String),
}

/// One decoded packet. Empty means not sent or not known, never zero.
/// The column names are the field names.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub received_s: f64,
    pub received_utc: String,
    /// `accepted`, `duplicate`, `restarted` or `other_unit`.
    pub status: &'static str,
    pub unit_id: Option<u8>,
    pub seq: u16,
    /// Packets missing directly before this one.
    pub lost_before: u64,
    pub tow_ms: Option<u32>,
    pub fix: &'static str,
    pub sats: u8,
    pub phase: Option<&'static str>,
    /// Position, altitude and descent rate as sent. Without a fix the
    /// tracker repeats old values, so check `fix`.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub alt_msl_m: Option<f64>,
    pub descent_ms: Option<f64>,
    /// The descent rate was at the limit of its field: the real one may be
    /// higher.
    pub descent_at_limit: Option<bool>,
    pub battery_v: Option<f64>,
    pub rssi_dbm: f64,
    pub snr_db: f64,
    // The rest is calculated, and only from a position that is current.
    pub alt_agl_m: Option<f64>,
    pub ground_distance_m: Option<f64>,
    pub bearing_deg: Option<f64>,
    /// Straight line from the tripod to the rocket.
    pub slant_range_m: Option<f64>,
    pub fix_age_s: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PhaseLoss {
    pub phase: &'static str,
    pub received: u64,
    /// Counted under the phase of the next packet that arrived.
    pub lost: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Site {
    /// `config`, or `pad average` if the config did not set it.
    pub source: &'static str,
    pub tripod_lat: f64,
    pub tripod_lon: f64,
    pub elevation_msl_m: Option<f64>,
}

/// Where the rocket was really found, and the settings to predict it with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrueLanding {
    pub position: Position,
    pub config: LandingConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Prediction {
    /// `None` for the last prediction of the flight.
    pub seconds_before_landing: Option<u32>,
    pub made_s: f64,
    /// From the predicted point to where the rocket was found.
    pub error_m: f64,
    pub radius_m: f64,
    pub inside_area: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LandingAccuracy {
    pub true_lat: f64,
    pub true_lon: f64,
    pub method: &'static str,
    /// The main parachute was not taken into account.
    pub single_stage: bool,
    /// First packet that said "landed". Without one there is only the last
    /// prediction, because the time before landing is not known.
    pub landed_s: Option<f64>,
    pub predictions: Vec<Prediction>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub log_start_utc: String,
    pub log_format: &'static str,
    /// Byte at which the log is cut off or damaged.
    pub log_damaged_at: Option<usize>,
    /// From the first to the last packet of our tracker.
    pub duration_s: Option<f64>,
    pub packets_received: u64,
    pub packets_lost: u64,
    pub loss_percent: Option<f64>,
    pub loss_by_phase: Vec<PhaseLoss>,
    pub duplicates: u64,
    pub tracker_restarts: u64,
    pub packets_from_other_units: u64,
    pub max_altitude_msl_m: Option<f64>,
    pub max_altitude_agl_m: Option<f64>,
    pub max_ground_distance_m: Option<f64>,
    pub max_slant_range_m: Option<f64>,
    pub min_battery_v: Option<f64>,
    pub decode: DecodeCounts,
    pub site: Option<Site>,
    /// Only if the true landing point was given.
    pub landing: Option<LandingAccuracy>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub rows: Vec<Row>,
    pub summary: Summary,
}

pub fn analyse(
    log: &Log,
    header: LogHeader,
    mut config: StateConfig,
    true_landing: Option<TrueLanding>,
) -> Report {
    // A tripod position set with a key press is not in the log. Without one
    // in the config, find the pad first, then go through the log again.
    let mut site_source = "config";
    if config.tripod.is_none() {
        let mut session = Session::new(header.format, config);
        let mut pad = None;
        for record in &log.records {
            session.receive(record.ms_since_start, &record.bytes);
            // Only a tracker that reports its phase can show that it is on
            // the pad. Stop at launch.
            match session.state.latest().and_then(|r| r.phase) {
                Some(Phase::Pad) => pad = session.state.pad_average(),
                Some(_) if pad.is_some() => break,
                _ => {}
            }
        }
        if let Some((position, altitude)) = pad {
            site_source = "pad average";
            config.tripod = Some(position);
            config.site_elevation_m.get_or_insert(altitude);
        }
    }

    let mut session = Session::new(header.format, config);
    session.landing = true_landing.map(|t| LandingPredictor::new(t.config));
    let mut predictions: Vec<Landing> = Vec::new();
    let mut rows = Vec::new();
    for record in &log.records {
        let now_ms = record.ms_since_start;
        // One read can hold several packets, and each row needs the state
        // right after its own packet.
        for byte in &record.bytes {
            let lost_so_far = session.state.loss().lost;
            for event in session.receive(now_ms, std::slice::from_ref(byte)) {
                if let Event::Telemetry(reading, update) = event {
                    let lost = match update {
                        Update::Accepted => session.state.loss().lost - lost_so_far,
                        _ => 0,
                    };
                    let time = header.start_unix_ms.saturating_add(i64::from(now_ms));
                    rows.push(row(now_ms, time, &reading, update, lost, &session.state));
                    let latest = session.predicted_landing();
                    if let Some(landing) = latest
                        && predictions.last() != Some(landing)
                    {
                        predictions.push(*landing);
                    }
                }
            }
        }
    }

    let site = config.tripod.map(|tripod| Site {
        source: site_source,
        tripod_lat: tripod.lat,
        tripod_lon: tripod.lon,
        elevation_msl_m: config.site_elevation_m,
    });
    let landing = true_landing.map(|t| landing_accuracy(&rows, &predictions, t));
    let summary = summarise(&rows, log, header, &session, site, landing);
    Report { rows, summary }
}

fn landing_accuracy(
    rows: &[Row],
    predictions: &[Landing],
    true_landing: TrueLanding,
) -> LandingAccuracy {
    let judge = |seconds: Option<u32>, landing: &Landing| {
        let error_m = distance_m(landing.center, true_landing.position);
        Prediction {
            seconds_before_landing: seconds,
            made_s: f64::from(landing.made_ms) / 1000.0,
            error_m,
            radius_m: landing.radius_m,
            inside_area: error_m <= landing.radius_m,
        }
    };
    let landed_s = rows
        .iter()
        .find(|r| r.counts() && r.phase == Some(phase_name(Phase::Landed)))
        .map(|r| r.received_s);
    let mut judged = Vec::new();
    if let Some(landed_s) = landed_s {
        for seconds in HORIZONS_S {
            // What was on the screen at that moment.
            let time = landed_s - f64::from(seconds);
            let shown = predictions
                .iter()
                .rev()
                .find(|p| f64::from(p.made_ms) / 1000.0 <= time);
            judged.extend(shown.map(|landing| judge(Some(seconds), landing)));
        }
    }
    judged.extend(predictions.last().map(|landing| judge(None, landing)));
    LandingAccuracy {
        true_lat: true_landing.position.lat,
        true_lon: true_landing.position.lon,
        method: match true_landing.config.method {
            Method::LineFit => "line fit",
            Method::Kalman => "kalman",
        },
        single_stage: true_landing.config.main.is_none(),
        landed_s,
        predictions: judged,
    }
}

fn row(
    now_ms: u32,
    unix_ms: i64,
    reading: &Reading,
    update: Update,
    lost_before: u64,
    state: &FlightState,
) -> Row {
    let ours = update != Update::OtherUnit;
    let current = ours && reading.fix.is_valid();
    let from_tripod = state.from_tripod().filter(|_| current);
    let alt_agl_m = state.altitude_agl_m().filter(|_| current);
    let (descent_ms, descent_at_limit) = match reading.descent {
        None => (None, None),
        Some(DescentRate::Exact(rate)) => (Some(rate), Some(false)),
        Some(DescentRate::AtLeast(rate)) => (Some(rate), Some(true)),
    };
    let tenths = |value: f64| (value * 10.0).round() / 10.0;
    Row {
        received_s: f64::from(now_ms) / 1000.0,
        received_utc: utc_text(unix_ms),
        status: match update {
            Update::Accepted => "accepted",
            Update::Duplicate => "duplicate",
            Update::Restarted => "restarted",
            Update::OtherUnit => "other_unit",
        },
        unit_id: reading.unit_id,
        seq: reading.seq,
        lost_before,
        tow_ms: reading.tow_ms,
        fix: match reading.fix {
            FixType::None => "none",
            FixType::DeadReckoning => "dead_reckoning",
            FixType::Fix2D => "2d",
            FixType::Fix3D => "3d",
        },
        sats: reading.sats,
        phase: reading.phase.map(phase_name),
        lat: reading.position.map(|p| p.lat),
        lon: reading.position.map(|p| p.lon),
        alt_msl_m: reading.alt_msl_m,
        descent_ms,
        descent_at_limit,
        battery_v: reading.battery_v,
        rssi_dbm: reading.rssi_dbm,
        snr_db: reading.snr_db,
        alt_agl_m: alt_agl_m.map(tenths),
        ground_distance_m: from_tripod.map(|(distance, _)| tenths(distance)),
        bearing_deg: from_tripod.map(|(_, bearing)| tenths(bearing)),
        slant_range_m: from_tripod
            .zip(alt_agl_m)
            .map(|((distance, _), up)| tenths(distance.hypot(up))),
        fix_age_s: state
            .fix_age_ms(now_ms)
            .filter(|_| ours)
            .map(|ms| f64::from(ms) / 1000.0),
    }
}

fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Pad => "pad",
        Phase::Boost => "boost",
        Phase::Coast => "coast",
        Phase::Descent => "descent",
        Phase::Landed => "landed",
    }
}

impl Row {
    /// A new packet from our tracker, not a repeat or someone else's.
    pub(crate) fn counts(&self) -> bool {
        matches!(self.status, "accepted" | "restarted")
    }

    /// Altitude, if it was measured for this packet.
    pub(crate) fn current_alt_msl_m(&self) -> Option<f64> {
        self.alt_msl_m.filter(|_| self.fix == "3d")
    }
}

fn summarise(
    rows: &[Row],
    log: &Log,
    header: LogHeader,
    session: &Session,
    site: Option<Site>,
    landing: Option<LandingAccuracy>,
) -> Summary {
    let ours: Vec<&Row> = rows.iter().filter(|r| r.counts()).collect();
    let max =
        |value: fn(&Row) -> Option<f64>| ours.iter().filter_map(|r| value(r)).reduce(f64::max);

    let received = ours.len() as u64;
    // Added up from the rows, because the live count starts again when the
    // tracker restarts.
    let lost: u64 = ours.iter().map(|r| r.lost_before).sum();
    let mut loss_by_phase: Vec<PhaseLoss> = Vec::new();
    for row in &ours {
        let phase = row.phase.unwrap_or("not sent");
        let index = match loss_by_phase.iter().position(|p| p.phase == phase) {
            Some(index) => index,
            None => {
                loss_by_phase.push(PhaseLoss {
                    phase,
                    received: 0,
                    lost: 0,
                });
                loss_by_phase.len() - 1
            }
        };
        loss_by_phase[index].received += 1;
        loss_by_phase[index].lost += row.lost_before;
    }

    Summary {
        log_start_utc: utc_text(header.start_unix_ms),
        log_format: match header.format {
            StreamFormat::Binary => "binary",
            StreamFormat::Text => "text",
        },
        log_damaged_at: log.damaged_at,
        duration_s: ours
            .first()
            .zip(ours.last())
            .map(|(first, last)| last.received_s - first.received_s),
        packets_received: received,
        packets_lost: lost,
        loss_percent: (received > 0).then(|| lost as f64 / (received + lost) as f64 * 100.0),
        loss_by_phase,
        duplicates: session.state.duplicates(),
        tracker_restarts: session.state.restarts(),
        packets_from_other_units: session.state.other_unit(),
        max_altitude_msl_m: max(Row::current_alt_msl_m),
        max_altitude_agl_m: max(|r| r.alt_agl_m),
        max_ground_distance_m: max(|r| r.ground_distance_m),
        max_slant_range_m: max(|r| r.slant_range_m),
        min_battery_v: ours.iter().filter_map(|r| r.battery_v).reduce(f64::min),
        decode: session.counts(),
        site,
        landing,
    }
}

impl Report {
    pub fn csv(&self) -> Result<Vec<u8>, ExportError> {
        let mut writer = csv::Writer::from_writer(Vec::new());
        for row in &self.rows {
            writer.serialize(row)?;
        }
        writer
            .into_inner()
            .map_err(|error| ExportError::Csv(error.into_error().into()))
    }

    pub fn json(&self) -> Result<String, ExportError> {
        Ok(serde_json::to_string_pretty(&self.summary)?)
    }

    /// File name and SVG of each plot. `None` if the log has no data for it.
    pub fn plots(&self) -> Result<Vec<(&'static str, Option<String>)>, ExportError> {
        plots::draw_all(self).map_err(ExportError::Plot)
    }
}

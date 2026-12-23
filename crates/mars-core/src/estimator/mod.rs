//! Predicts where the rocket will land, during descent only.
//!
//! Two methods estimate how the rocket moves now: [`line_fit`] and
//! [`kalman`]. From there the prediction is the same for both: under a
//! parachute the rocket drifts with the wind until it reaches the ground.

mod kalman;
mod line_fit;

use crate::geo::{Position, local, offset};
use crate::packet::{FixType, Phase};
use crate::reading::DescentRate;
use crate::state::FlightState;
use kalman::Kalman;
use line_fit::LineFit;
use std::fmt::Debug;

// Noise settings, tuned on simulated flights so that the area holds the true
// landing point about 95 % of the time. See docs/landing-estimator.md.

/// Standard deviation of a GPS position in metres.
const GPS_HORIZONTAL_M: f64 = 4.0;
const GPS_VERTICAL_M: f64 = 6.0;
/// Standard deviation of the descent rate the tracker sends.
const DESCENT_RATE_MS: f64 = 0.3;
/// How fast the wind wanders: variance of its change in 1 s, per axis.
const WIND_CHANGE: f64 = 0.05;
/// Relative error of the descent rates we assume for the rest of the way.
const RATE_ERROR: f64 = 0.10;
/// Wind is weaker near the ground, so the rocket drifts less far than its
/// speed now suggests. Relative error of the drift until the next parachute
/// stage or the ground, and of the drift under a main parachute that is still
/// to open. The second is larger because that air is further below.
const WIND_WEAKENS: f64 = 0.05;
const WIND_WEAKENS_MAIN: f64 = 0.27;

/// 95 % of a two-dimensional normal distribution lies within this many
/// standard deviations: sqrt(-2 ln 0.05).
const RADIUS_95: f64 = 2.448;

const MIN_FIXES: usize = 3;
const MIN_DESCENT_MS: f64 = 1.0;

/// One new fix during descent, in metres east, north and up.
#[derive(Debug, Clone, Copy)]
struct Fix {
    t_s: f64,
    position: [f64; 3],
    /// As sent by the tracker, positive is down. Much more accurate than
    /// comparing altitudes.
    descent_ms: Option<f64>,
}

/// Position and velocity along one axis, with their uncertainty.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Axis {
    position: f64,
    velocity: f64,
    position_var: f64,
    velocity_var: f64,
    covariance: f64,
}

impl Axis {
    /// Variance of the position after `t` seconds of drifting with a wind
    /// that keeps changing.
    fn position_var_after(&self, t: f64) -> f64 {
        self.position_var
            + 2.0 * t * self.covariance
            + t * t * self.velocity_var
            + WIND_CHANGE * t.powi(3) / 3.0
    }
}

/// Estimates how the rocket moves at the time of the latest fix.
trait Estimator: Debug + Send {
    fn add(&mut self, fix: &Fix);
    /// East, north and up. `None` until there is enough data.
    fn motion(&self) -> Option<[Axis; 3]>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    LineFit,
    Kalman,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MainParachute {
    pub deploy_agl_m: f64,
    pub descent_rate_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LandingConfig {
    pub method: Method,
    /// Without this, the current descent rate is assumed all the way down.
    pub main: Option<MainParachute>,
}

/// Where the rocket is expected to land: an area, not a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landing {
    pub center: Position,
    /// The rocket should land within this distance 95 % of the time.
    pub radius_m: f64,
    pub landing_ms: u32,
    /// Time of the fix this is based on.
    pub made_ms: u32,
    /// The main parachute was not taken into account.
    pub single_stage: bool,
}

#[derive(Debug)]
pub struct LandingPredictor {
    config: LandingConfig,
    estimator: Box<dyn Estimator>,
    /// The first fix of the descent: the centre of the local coordinates.
    origin: Option<Position>,
    fixes: usize,
    last_fix_ms: Option<u32>,
    latest: Option<Landing>,
}

impl LandingPredictor {
    pub fn new(config: LandingConfig) -> Self {
        Self {
            config,
            estimator: match config.method {
                Method::LineFit => Box::new(LineFit::default()),
                Method::Kalman => Box::new(Kalman::default()),
            },
            origin: None,
            fixes: 0,
            last_fix_ms: None,
            latest: None,
        }
    }

    /// The last prediction. It stays after packets stop; show its age.
    pub fn latest(&self) -> Option<&Landing> {
        self.latest.as_ref()
    }

    /// Call this after each packet.
    pub fn update(&mut self, state: &FlightState) {
        let Some(reading) = state.latest() else {
            return;
        };
        if reading.phase != Some(Phase::Descent) || reading.fix != FixType::Fix3D {
            return;
        }
        // The track holds each fix once, however often it was repeated.
        let Some(point) = state.track().last() else {
            return;
        };
        if self.last_fix_ms == Some(point.ms) {
            return;
        }
        // Heights are above the ground the rocket will land on, which we
        // take to be as high as the launch site.
        let ground = state
            .config()
            .site_elevation_m
            .or_else(|| state.pad_average().map(|(_, altitude)| altitude));
        let (Some(altitude), Some(ground)) = (point.alt_msl_m, ground) else {
            return;
        };
        self.last_fix_ms = Some(point.ms);
        self.fixes += 1;
        let origin = *self.origin.get_or_insert(point.position);
        let (east, north) = local(origin, point.position);
        self.estimator.add(&Fix {
            t_s: f64::from(point.ms) / 1000.0,
            position: [east, north, altitude - ground],
            descent_ms: match reading.descent {
                Some(DescentRate::Exact(rate)) => Some(rate),
                _ => None,
            },
        });
        if self.fixes >= MIN_FIXES
            && let Some(motion) = self.estimator.motion()
            && let Some(landing) = predict(&motion, self.config.main, origin, point.ms)
        {
            self.latest = Some(landing);
        }
    }
}

fn predict(
    motion: &[Axis; 3],
    main: Option<MainParachute>,
    origin: Position,
    now_ms: u32,
) -> Option<Landing> {
    let [east, north, up] = motion;
    let rate = -up.velocity;
    if rate.is_nan() || rate < MIN_DESCENT_MS {
        return None;
    }
    let height = up.position.max(0.0);

    // Time at the current rate, then time at the main parachute's rate.
    let (now_s, main_s) = match main {
        Some(main) if height > main.deploy_agl_m => (
            (height - main.deploy_agl_m) / rate,
            main.deploy_agl_m / main.descent_rate_ms,
        ),
        // The main parachute needs a moment to slow the rocket down. If it
        // still falls fast further down, the parachute has failed.
        Some(main) if height > 0.8 * main.deploy_agl_m && rate > 1.5 * main.descent_rate_ms => {
            (0.0, height / main.descent_rate_ms)
        }
        _ => (height / rate, 0.0),
    };
    let time_s = now_s + main_s;
    let time_var = up.position_var / (rate * rate)
        + (now_s * RATE_ERROR).powi(2)
        + (main_s * RATE_ERROR).powi(2)
        + now_s * now_s * up.velocity_var / (rate * rate);

    let drift_var = time_var + (now_s * WIND_WEAKENS + main_s * WIND_WEAKENS_MAIN).powi(2);

    let variance =
        |axis: &Axis| axis.position_var_after(time_s) + axis.velocity * axis.velocity * drift_var;
    let radius_m = RADIUS_95 * ((variance(east) + variance(north)) / 2.0).sqrt();
    let east_m = east.position + east.velocity * time_s;
    let north_m = north.position + north.velocity * time_s;
    if ![radius_m, east_m, north_m, time_s]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    Some(Landing {
        center: offset(origin, east_m, north_m),
        radius_m,
        landing_ms: now_ms.saturating_add((time_s * 1000.0) as u32),
        made_ms: now_ms,
        single_stage: main.is_none(),
    })
}

#[cfg(test)]
mod tests;

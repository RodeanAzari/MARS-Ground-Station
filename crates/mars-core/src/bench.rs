//! Compares the two landing estimators on the same simulated flights.

use crate::estimator::{Landing, LandingConfig, LandingPredictor, MainParachute, Method};
use crate::geo::distance_m;
use crate::rawlog::StreamFormat;
use crate::session::Session;
use crate::sim::{Conditions, Rng, SimConfig, SimConfigError, simulate_in};
use crate::state::StateConfig;

/// Seconds before landing at which the predictions are judged.
pub const HORIZONS_S: [u32; 3] = [60, 30, 10];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    pub method: Method,
    pub seconds_before: u32,
    /// Flights that had a prediction at this time.
    pub flights: usize,
    pub median_error_m: f64,
    pub p95_error_m: f64,
    pub median_radius_m: f64,
    /// How often the rocket landed inside the "95 %" area.
    pub inside_percent: f64,
}

/// Runs `runs` flights with seeds from `first_seed` on. With `know_main`
/// the estimators are told the nominal parachute values, which the real
/// flight does not match exactly.
pub fn compare(first_seed: u64, runs: u64, know_main: bool) -> Result<Vec<Score>, SimConfigError> {
    let methods = [Method::LineFit, Method::Kalman];
    // Per method and horizon: error and radius of each flight.
    let mut results = vec![Vec::new(); methods.len() * HORIZONS_S.len()];
    for seed in first_seed..first_seed.saturating_add(runs) {
        let (config, conditions, nominal) = scenario(seed);
        let flight = simulate_in(&config, &conditions)?;
        for (m, &method) in methods.iter().enumerate() {
            let mut session = Session::new(StreamFormat::Binary, StateConfig::default());
            session.landing = Some(LandingPredictor::new(LandingConfig {
                method,
                main: know_main.then_some(nominal),
            }));
            let mut predictions: Vec<Landing> = Vec::new();
            for chunk in &flight.chunks {
                session.receive(chunk.ms_since_start, &chunk.bytes);
                let latest = session.landing.as_ref().and_then(|l| l.latest());
                if let Some(landing) = latest
                    && predictions.last() != Some(landing)
                {
                    predictions.push(*landing);
                }
            }
            for (h, seconds) in HORIZONS_S.iter().enumerate() {
                // What was on the screen at that moment.
                let time = flight.landed_ms.saturating_sub(seconds * 1000);
                if let Some(shown) = predictions.iter().rev().find(|p| p.made_ms <= time) {
                    let error = distance_m(shown.center, flight.landing);
                    results[m * HORIZONS_S.len() + h].push((error, shown.radius_m));
                }
            }
        }
    }
    let mut scores = Vec::new();
    for (i, flights) in results.iter().enumerate() {
        let inside = flights.iter().filter(|(error, radius)| error <= radius);
        scores.push(Score {
            method: methods[i / HORIZONS_S.len()],
            seconds_before: HORIZONS_S[i % HORIZONS_S.len()],
            flights: flights.len(),
            median_error_m: quantile(flights.iter().map(|f| f.0), 0.5),
            p95_error_m: quantile(flights.iter().map(|f| f.0), 0.95),
            median_radius_m: quantile(flights.iter().map(|f| f.1), 0.5),
            inside_percent: inside.count() as f64 / flights.len() as f64 * 100.0,
        });
    }
    Ok(scores)
}

/// A flight in random conditions, and what the team believes about its main
/// parachute.
fn scenario(seed: u64) -> (SimConfig, Conditions, MainParachute) {
    let mut rng = Rng::new(seed, 5);
    let mut between = |low: f64, high: f64| low + (high - low) * rng.uniform();
    let nominal = MainParachute {
        deploy_agl_m: between(200.0, 450.0),
        descent_rate_ms: between(5.0, 8.0),
    };
    let config = SimConfig {
        seed,
        loss: between(0.0, 0.4),
        noise_m: between(2.0, 5.0),
        wind_ms: between(0.0, 10.0),
    };
    let conditions = Conditions {
        drogue_rate_ms: between(18.0, 32.0),
        main_rate_ms: nominal.descent_rate_ms * between(0.85, 1.15),
        main_deploy_agl_m: nominal.deploy_agl_m + between(-20.0, 20.0),
        wind_turn_deg_per_km: between(-30.0, 30.0),
        gust_ms: between(0.0, 1.5),
        thin_air: true,
    };
    (config, conditions, nominal)
}

/// NaN if there are no values.
fn quantile(values: impl Iterator<Item = f64>, q: f64) -> f64 {
    let mut values: Vec<f64> = values.collect();
    values.sort_by(f64::total_cmp);
    let index = (q * values.len() as f64).ceil() as usize;
    values
        .get(index.saturating_sub(1))
        .copied()
        .unwrap_or(f64::NAN)
}

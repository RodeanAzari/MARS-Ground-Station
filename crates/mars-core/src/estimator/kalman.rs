//! A Kalman filter with position and velocity on each axis. It assumes a
//! constant velocity that drifts a little, because the wind changes.

use super::{Axis, DESCENT_RATE_MS, Estimator, Fix, GPS_HORIZONTAL_M, GPS_VERTICAL_M};

/// Variance of the change in 1 s, as for `WIND_CHANGE`. Higher than that,
/// because the wind also changes as the rocket falls through it.
const DRIFT_CHANGE: f64 = 0.1;
/// The descent rate changes much faster than the wind, above all when the
/// main parachute opens.
const DESCENT_CHANGE: f64 = 5.0;
/// Before the second fix the velocity could be anything of this order.
const FIRST_VELOCITY_MS: f64 = 30.0;

#[derive(Debug, Default)]
pub(super) struct Kalman {
    /// Time of the last fix and the state at that time.
    state: Option<(f64, [Axis; 3])>,
}

impl Estimator for Kalman {
    fn add(&mut self, fix: &Fix) {
        let noise = [GPS_HORIZONTAL_M, GPS_HORIZONTAL_M, GPS_VERTICAL_M].map(|m| m * m);
        let change = [DRIFT_CHANGE, DRIFT_CHANGE, DESCENT_CHANGE];
        let mut axes = match self.state {
            // After lost packets the time step is longer, and the
            // uncertainty grows with it.
            Some((t, axes)) => {
                let mut axes = axes;
                for i in 0..3 {
                    axes[i] = predict(&axes[i], (fix.t_s - t).max(0.0), change[i]);
                    axes[i] = correct_position(&axes[i], fix.position[i], noise[i]);
                }
                axes
            }
            None => [0, 1, 2].map(|i| Axis {
                position: fix.position[i],
                velocity: 0.0,
                position_var: noise[i],
                velocity_var: FIRST_VELOCITY_MS * FIRST_VELOCITY_MS,
                covariance: 0.0,
            }),
        };
        if let Some(rate) = fix.descent_ms {
            axes[2] = correct_velocity(&axes[2], -rate, DESCENT_RATE_MS * DESCENT_RATE_MS);
        }
        self.state = Some((fix.t_s, axes));
    }

    fn motion(&self) -> Option<[Axis; 3]> {
        self.state.map(|(_, axes)| axes)
    }
}

pub(super) fn predict(a: &Axis, dt: f64, change: f64) -> Axis {
    Axis {
        position: a.position + a.velocity * dt,
        velocity: a.velocity,
        position_var: a.position_var
            + 2.0 * dt * a.covariance
            + dt * dt * a.velocity_var
            + change * dt.powi(3) / 3.0,
        velocity_var: a.velocity_var + change * dt,
        covariance: a.covariance + dt * a.velocity_var + change * dt * dt / 2.0,
    }
}

pub(super) fn correct_position(a: &Axis, measured: f64, noise: f64) -> Axis {
    let total = a.position_var + noise;
    let (gain_p, gain_v) = (a.position_var / total, a.covariance / total);
    let error = measured - a.position;
    Axis {
        position: a.position + gain_p * error,
        velocity: a.velocity + gain_v * error,
        position_var: (1.0 - gain_p) * a.position_var,
        velocity_var: a.velocity_var - gain_v * a.covariance,
        covariance: (1.0 - gain_p) * a.covariance,
    }
}

pub(super) fn correct_velocity(a: &Axis, measured: f64, noise: f64) -> Axis {
    let total = a.velocity_var + noise;
    let (gain_p, gain_v) = (a.covariance / total, a.velocity_var / total);
    let error = measured - a.velocity;
    Axis {
        position: a.position + gain_p * error,
        velocity: a.velocity + gain_v * error,
        position_var: a.position_var - gain_p * a.covariance,
        velocity_var: (1.0 - gain_v) * a.velocity_var,
        covariance: (1.0 - gain_v) * a.covariance,
    }
}

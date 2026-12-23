//! A straight line through the last five fixes (least squares).

use super::{Axis, DESCENT_RATE_MS, Estimator, Fix, GPS_HORIZONTAL_M, GPS_VERTICAL_M, MIN_FIXES};
use std::collections::VecDeque;

const FIXES: usize = 5;

#[derive(Debug, Default)]
pub(super) struct LineFit {
    fixes: VecDeque<Fix>,
}

impl Estimator for LineFit {
    fn add(&mut self, fix: &Fix) {
        if self.fixes.len() == FIXES {
            self.fixes.pop_front();
        }
        self.fixes.push_back(*fix);
    }

    fn motion(&self) -> Option<[Axis; 3]> {
        let latest = self.fixes.back()?;
        if self.fixes.len() < MIN_FIXES {
            return None;
        }
        let mut up = self.fit(2, latest.t_s, GPS_VERTICAL_M)?;
        if let Some(rate) = latest.descent_ms {
            up.velocity = -rate;
            up.velocity_var = DESCENT_RATE_MS * DESCENT_RATE_MS;
        }
        Some([
            self.fit(0, latest.t_s, GPS_HORIZONTAL_M)?,
            self.fit(1, latest.t_s, GPS_HORIZONTAL_M)?,
            up,
        ])
    }
}

impl LineFit {
    /// The line's value and slope at time `t`.
    fn fit(&self, axis: usize, t: f64, gps_m: f64) -> Option<Axis> {
        let n = self.fixes.len() as f64;
        let mean_t = self.fixes.iter().map(|f| f.t_s).sum::<f64>() / n;
        let mean_x = self.fixes.iter().map(|f| f.position[axis]).sum::<f64>() / n;
        let (mut tt, mut tx) = (0.0, 0.0);
        for fix in &self.fixes {
            tt += (fix.t_s - mean_t).powi(2);
            tx += (fix.t_s - mean_t) * (fix.position[axis] - mean_x);
        }
        // All at the same time: no line.
        if tt <= 0.0 {
            return None;
        }
        let slope = tx / tt;
        let ahead = t - mean_t;
        let noise = gps_m * gps_m;
        Some(Axis {
            position: mean_x + slope * ahead,
            velocity: slope,
            position_var: noise * (1.0 / n + ahead * ahead / tt),
            velocity_var: noise / tt,
            covariance: noise * ahead / tt,
        })
    }
}

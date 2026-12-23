use super::kalman::{correct_position, correct_velocity, predict as predict_axis};
use super::*;
use crate::geo::distance_m;
use crate::reading::Reading;
use crate::state::{StateConfig, Update};

const ORIGIN: Position = Position {
    lat: 48.4758,
    lon: -81.3305,
};
const GROUND_M: f64 = 295.0;
const MAIN: MainParachute = MainParachute {
    deploy_agl_m: 300.0,
    descent_rate_ms: 6.0,
};
const METHODS: [Method; 2] = [Method::LineFit, Method::Kalman];

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs()))
}

/// Exactly known motion.
fn exact(position: f64, velocity: f64) -> Axis {
    Axis {
        position,
        velocity,
        position_var: 0.0,
        velocity_var: 0.0,
        covariance: 0.0,
    }
}

/// East and north of the predicted point, time to landing and radius.
fn landing(motion: [Axis; 3], main: Option<MainParachute>) -> (f64, f64, f64, f64) {
    let landing = predict(&motion, main, ORIGIN, 1000).unwrap();
    let (east, north) = local(ORIGIN, landing.center);
    let seconds = f64::from(landing.landing_ms - 1000) / 1000.0;
    (east, north, seconds, landing.radius_m)
}

fn assert_lands(motion: [Axis; 3], main: Option<MainParachute>, expected: (f64, f64, f64)) {
    let (east, north, seconds, _) = landing(motion, main);
    let (e, n, s) = expected;
    assert!(
        (east - e).abs() < 0.01 && (north - n).abs() < 0.01 && (seconds - s).abs() < 0.002,
        "{east} {north} {seconds}, expected {expected:?}"
    );
}

#[test]
fn both_parachute_stages_are_added_up() {
    let falling = |height, rate: f64| [exact(100.0, 5.0), exact(0.0, -3.0), exact(height, -rate)];
    // 700 m at 20 m/s, then 300 m at 6 m/s: 35 s + 50 s.
    assert_lands(falling(1000.0, 20.0), Some(MAIN), (525.0, -255.0, 85.0));
    // Without the main parachute it seems to land far too early.
    assert_lands(falling(1000.0, 20.0), None, (350.0, -150.0, 50.0));
    // Already under the main parachute: believe the measured rate.
    assert_lands(falling(200.0, 5.0), Some(MAIN), (300.0, -120.0, 40.0));
    // Just below its height and still slowing down.
    assert_lands(falling(270.0, 20.0), Some(MAIN), (325.0, -135.0, 45.0));
    // Far below it and still fast: it did not open.
    assert_lands(falling(200.0, 20.0), Some(MAIN), (150.0, -30.0, 10.0));
    // Below the ground level we assumed: landing now, not in the past.
    assert_lands(falling(-20.0, 5.0), Some(MAIN), (100.0, 0.0, 0.0));
}

#[test]
fn no_prediction_below_one_metre_per_second() {
    let at = |rate: f64| {
        let motion = [exact(0.0, 1.0), exact(0.0, 1.0), exact(100.0, -rate)];
        predict(&motion, None, ORIGIN, 0)
    };
    assert!(at(1.0).is_some());
    for rate in [0.99, 0.0, -20.0, f64::NAN] {
        assert_eq!(at(rate), None, "{rate}");
    }
    let lost = [exact(f64::NAN, 1.0), exact(0.0, 1.0), exact(100.0, -5.0)];
    assert_eq!(predict(&lost, None, ORIGIN, 0), None);
}

#[test]
fn the_radius_follows_from_the_uncertainties() {
    // Only the position is uncertain, and it is about to land.
    let uncertain = Axis {
        position_var: 25.0,
        ..exact(0.0, 0.0)
    };
    let (.., radius) = landing([uncertain, uncertain, exact(0.0, -5.0)], None);
    // 95 % of a circular normal distribution is within sqrt(5.991) sigma.
    assert!((radius - 5.0 * 5.991_f64.sqrt()).abs() < 0.01, "{radius}");

    // Every source of uncertainty makes the area larger.
    let motion = [exact(0.0, 5.0), exact(0.0, 0.0), exact(500.0, -10.0)];
    let radius_of = |motion, main| landing(motion, main).3;
    let base = radius_of(motion, None);
    let mut faster_wind = motion;
    faster_wind[0].velocity = 10.0;
    let mut unsure_velocity = motion;
    unsure_velocity[1].velocity_var = 1.0;
    let mut unsure_height = motion;
    unsure_height[2].position_var = 2500.0;
    let mut unsure_rate = motion;
    unsure_rate[2].velocity_var = 4.0;
    let mut higher = motion;
    higher[2].position = 1000.0;
    for (i, changed) in [
        faster_wind,
        unsure_velocity,
        unsure_height,
        unsure_rate,
        higher,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(radius_of(changed, None) > base + 1.0, "{i}");
    }
}

#[test]
fn both_methods_find_an_exact_straight_flight() {
    for method in METHODS {
        let mut estimator: Box<dyn Estimator> = match method {
            Method::LineFit => Box::new(LineFit::default()),
            Method::Kalman => Box::new(Kalman::default()),
        };
        // Uneven steps, as when packets are lost.
        for t in [0.0, 2.0, 4.0, 10.0, 12.0, 20.0, 22.0, 24.0, 26.0, 28.0] {
            estimator.add(&Fix {
                t_s: 100.0 + t,
                position: [7.0 * t, 50.0 - 4.0 * t, 900.0 - 20.0 * t],
                descent_ms: Some(20.0),
            });
        }
        let [east, north, up] = estimator.motion().unwrap();
        for (axis, position, velocity) in
            [(east, 196.0, 7.0), (north, -62.0, -4.0), (up, 340.0, -20.0)]
        {
            assert!(
                (axis.position - position).abs() < 0.5,
                "{method:?} {axis:?}"
            );
            assert!(
                (axis.velocity - velocity).abs() < 0.1,
                "{method:?} {axis:?}"
            );
        }
    }
}

#[test]
fn the_line_fit_uses_five_fixes_and_the_sent_descent_rate() {
    let mut fit = LineFit::default();
    let mut add = |t: f64, east: f64, descent_ms| {
        fit.add(&Fix {
            t_s: t,
            position: [east, 0.0, 500.0 - 10.0 * t],
            descent_ms,
        });
        fit.motion()
    };
    add(0.0, 9999.0, None);
    // Regression by hand: t = 1..5, x = 1 3 2 5 4 gives slope 0.8, mean 3.
    for (t, x) in [(1.0, 1.0), (2.0, 3.0), (3.0, 2.0), (4.0, 5.0)] {
        add(t, x, None);
    }
    let [east, _, up] = add(5.0, 4.0, None).unwrap();
    assert!(
        close(east.velocity, 0.8) && close(east.position, 4.6),
        "{east:?}"
    );
    // Variances for noise s^2 = 16: slope s^2/10, end point s^2 (1/5 + 4/10).
    assert!(close(east.velocity_var, 1.6) && close(east.position_var, 9.6));
    assert!(close(east.covariance, 3.2));
    assert!(close(up.velocity, -10.0));
    let [.., up] = add(6.0, 4.0, Some(12.5)).unwrap();
    assert_eq!(up.velocity, -12.5);
}

/// With a constant velocity and no knowledge at the start, a Kalman filter
/// and least squares are the same calculation.
#[test]
fn without_changing_wind_the_kalman_filter_equals_least_squares() {
    let data = [
        (0.0, 3.0),
        (2.0, 11.0),
        (4.0, 9.0),
        (10.0, 31.0),
        (12.0, 30.0),
    ];
    let noise = GPS_HORIZONTAL_M * GPS_HORIZONTAL_M;
    let mut axis = Axis {
        position_var: 1e9,
        velocity_var: 1e9,
        ..exact(0.0, 0.0)
    };
    let mut fit = LineFit::default();
    let mut last = 0.0;
    for (t, x) in data {
        axis = correct_position(&predict_axis(&axis, t - last, 0.0), x, noise);
        last = t;
        fit.add(&Fix {
            t_s: t,
            position: [x, 0.0, 0.0],
            descent_ms: None,
        });
    }
    let [line, ..] = fit.motion().unwrap();
    for (kalman, line) in [
        (axis.position, line.position),
        (axis.velocity, line.velocity),
        (axis.position_var, line.position_var),
        (axis.velocity_var, line.velocity_var),
        (axis.covariance, line.covariance),
    ] {
        assert!((kalman - line).abs() < 1e-3, "{kalman} {line}");
    }
}

#[test]
fn one_long_step_equals_many_short_ones() {
    let start = Axis {
        position: 10.0,
        velocity: 3.0,
        position_var: 4.0,
        velocity_var: 2.0,
        covariance: -1.0,
    };
    let long = predict_axis(&start, 8.0, 0.5);
    let mut short = start;
    for _ in 0..16 {
        short = predict_axis(&short, 0.5, 0.5);
    }
    for (a, b) in [
        (long.position, short.position),
        (long.velocity, short.velocity),
        (long.position_var, short.position_var),
        (long.velocity_var, short.velocity_var),
        (long.covariance, short.covariance),
        // The prediction down to the ground uses the same formula.
        (
            Axis { ..start }.position_var_after(8.0),
            predict_axis(&start, 8.0, WIND_CHANGE).position_var,
        ),
    ] {
        assert!(close(a, b), "{a} {b}");
    }
    assert!(long.position_var > start.position_var);
}

/// Measuring the velocity is measuring the position with the roles swapped.
#[test]
fn both_corrections_agree() {
    let swap = |a: Axis| Axis {
        position: a.velocity,
        velocity: a.position,
        position_var: a.velocity_var,
        velocity_var: a.position_var,
        covariance: a.covariance,
    };
    let axis = Axis {
        position: 10.0,
        velocity: 3.0,
        position_var: 4.0,
        velocity_var: 2.0,
        covariance: 1.5,
    };
    let direct = correct_velocity(&axis, 5.0, 0.7);
    let swapped = swap(correct_position(&swap(axis), 5.0, 0.7));
    assert!(close(direct.position, swapped.position), "{direct:?}");
    assert!(close(direct.velocity, swapped.velocity), "{direct:?}");
    assert!(close(direct.position_var, swapped.position_var));
    assert!(close(direct.velocity_var, swapped.velocity_var));
    assert!(close(direct.covariance, swapped.covariance));
}

struct Flight {
    state: FlightState,
    predictor: LandingPredictor,
}

impl Flight {
    fn new(method: Method, main: Option<MainParachute>) -> Self {
        Self {
            state: FlightState::new(StateConfig {
                site_elevation_m: Some(GROUND_M),
                ..StateConfig::default()
            }),
            predictor: LandingPredictor::new(LandingConfig { method, main }),
        }
    }

    fn receive(&mut self, seq: u16, change: impl Fn(&mut Reading)) -> Option<Landing> {
        let mut reading = descending(seq);
        change(&mut reading);
        self.state.update(u32::from(seq) * 2000, &reading);
        self.predictor.update(&self.state);
        self.predictor.latest().copied()
    }
}

/// 20 m/s down from 1000 m, 5 m/s to the east.
fn descending(seq: u16) -> Reading {
    let t = f64::from(seq) * 2.0;
    Reading {
        seq,
        fix: FixType::Fix3D,
        sats: 12,
        position: Some(offset(ORIGIN, 5.0 * t, 0.0)),
        alt_msl_m: Some(GROUND_M + 1000.0 - 20.0 * t),
        rssi_dbm: -60.0,
        snr_db: 9.0,
        unit_id: Some(7),
        tow_ms: Some(u32::from(seq) * 2000),
        descent: Some(DescentRate::Exact(20.0)),
        battery_v: None,
        phase: Some(Phase::Descent),
    }
}

#[test]
fn the_third_fix_of_the_descent_gives_the_first_prediction() {
    for method in METHODS {
        let mut flight = Flight::new(method, Some(MAIN));
        assert_eq!(flight.receive(0, |_| {}), None);
        assert_eq!(flight.receive(1, |_| {}), None);
        let landing = flight.receive(2, |_| {}).unwrap();
        // 920 m up: 31 s + 50 s, from 20 m east.
        let expected = offset(ORIGIN, 20.0 + 5.0 * 81.0, 0.0);
        let error = distance_m(landing.center, expected);
        assert!(error < 30.0, "{method:?} {error}");
        assert_eq!(landing.made_ms, 4000);
        assert!(landing.landing_ms.abs_diff(85_000) < 500, "{landing:?}");
        assert!(!landing.single_stage);

        let mut flight = Flight::new(method, None);
        let last = (0..3).filter_map(|seq| flight.receive(seq, |_| {})).last();
        assert!(last.unwrap().single_stage);
    }
}

#[test]
fn only_new_3d_fixes_of_the_descent_count() {
    type Spoil = fn(&mut Reading);
    let unusable: [(&str, Spoil); 7] = [
        ("coast", |r| r.phase = Some(Phase::Coast)),
        ("landed", |r| r.phase = Some(Phase::Landed)),
        ("no phase", |r| r.phase = None),
        ("2D", |r| r.fix = FixType::Fix2D),
        ("no fix", |r| r.fix = FixType::None),
        // The tracker repeats its last fix with the same time.
        ("repeated", |r| r.tow_ms = Some(2000)),
        ("no altitude", |r| r.alt_msl_m = None),
    ];
    for (name, spoil) in unusable {
        let mut flight = Flight::new(Method::LineFit, Some(MAIN));
        flight.receive(0, |_| {});
        flight.receive(1, |_| {});
        for seq in 2..8 {
            assert_eq!(flight.receive(seq, spoil), None, "{name}");
        }
        assert!(flight.receive(8, |_| {}).is_some(), "{name}");
    }
}

#[test]
fn the_last_prediction_stays_after_the_descent() {
    let mut flight = Flight::new(Method::LineFit, Some(MAIN));
    let last = (0..5).filter_map(|seq| flight.receive(seq, |_| {})).last();
    assert!(last.is_some());
    assert_eq!(flight.receive(5, |r| r.phase = Some(Phase::Landed)), last);
    assert_eq!(flight.receive(6, |r| r.fix = FixType::None), last);
}

#[test]
fn heights_are_above_the_site_or_else_the_pad() {
    let mut flight = Flight::new(Method::LineFit, Some(MAIN));
    let known = (0..3).filter_map(|seq| flight.receive(seq, |_| {})).last();

    let mut flight = Flight::new(Method::LineFit, Some(MAIN));
    flight.state = FlightState::default();
    // Nothing to measure the height from.
    for seq in 0..3 {
        assert_eq!(flight.receive(seq, |_| {}), None);
    }
    let mut flight = Flight::new(Method::LineFit, Some(MAIN));
    flight.state = FlightState::default();
    let on_pad = Reading {
        alt_msl_m: Some(GROUND_M),
        phase: Some(Phase::Pad),
        tow_ms: Some(1),
        ..descending(u16::MAX)
    };
    assert_eq!(flight.state.update(0, &on_pad), Update::Accepted);
    let from_pad = (0..3).filter_map(|seq| flight.receive(seq, |_| {})).last();
    assert!(known.is_some());
    assert_eq!(from_pad, known);
}

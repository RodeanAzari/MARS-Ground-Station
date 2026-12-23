//! Simulated flight: produces the bytes a real receiver would send.
//!
//! The physics is simple on purpose (constant boost, quadratic drag,
//! parachutes that settle at a fixed speed). It exercises the software; it
//! does not predict how our rocket will fly.

use crate::frame;
use crate::geo::EARTH_RADIUS_M;
use crate::packet::{FixType, FlightPacket, Message, Phase, Telemetry};
use std::f64::consts::{PI, TAU};
use thiserror::Error;

// Launch site: the example position from the build specification.
const SITE_LAT: f64 = 48.4758;
const SITE_LON: f64 = -81.3305;
const SITE_ELEVATION_M: f64 = 295.0;

/// The simulated tracker's unit ID.
pub const UNIT_ID: u8 = 7;
const PACKET_INTERVAL_MS: u32 = 2000;
const STEP_MS: u32 = 10;

const FIRST_FIX_MS: u32 = 10_000;
/// Leaves time for the 30 packets the go/no-go screen wants.
const LAUNCH_MS: u32 = 70_000;
const BOOST_MS: u32 = 3_500;
/// GPS is lost at launch and comes back during coast.
const GPS_BACK_MS: u32 = LAUNCH_MS + 12_000;
const AFTER_LANDING_MS: u32 = 30_000;

const GRAVITY: f64 = 9.81;
const BOOST_ACCELERATION: f64 = 85.0;
const LAUNCH_TILT_RAD: f64 = 0.07;
const DRAG_PER_M: f64 = 0.0002;
const DROGUE_RATE: f64 = 25.0;
const MAIN_RATE: f64 = 6.0;
const MAIN_DEPLOY_AGL_M: f64 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimConfig {
    pub seed: u64,
    /// Fraction of packets lost, 0 to 1.
    pub loss: f64,
    /// Standard deviation of the horizontal GPS error in metres.
    pub noise_m: f64,
    /// Wind speed 10 m above ground in m/s. It is stronger higher up.
    pub wind_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct SimConfigError(&'static str);

/// Bytes as they would come out of one read of the serial port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub ms_since_start: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimFlight {
    pub chunks: Vec<Chunk>,
    /// The packets that reached the receiver, for checking the decoder.
    pub received: Vec<Telemetry>,
    /// How many packets the flight unit transmitted, including lost ones.
    pub sent: usize,
}

/// The same configuration always gives the same flight.
pub fn simulate(config: &SimConfig) -> Result<SimFlight, SimConfigError> {
    if !(0.0..=1.0).contains(&config.loss) {
        return Err(SimConfigError("loss must be between 0 and 1"));
    }
    if !(0.0..=1000.0).contains(&config.noise_m) {
        return Err(SimConfigError("noise must be between 0 and 1000 m"));
    }
    if !(0.0..=50.0).contains(&config.wind_ms) {
        return Err(SimConfigError("wind must be between 0 and 50 m/s"));
    }

    // Separate random streams, so that changing the loss does not also
    // change the trajectory or the GPS errors.
    let mut path_rng = Rng::new(config.seed, 1);
    let mut gps_rng = Rng::new(config.seed, 2);
    let mut radio_rng = Rng::new(config.seed, 3);

    let mut rocket = Rocket::new(config.wind_ms, &mut path_rng);
    let mut tracker = Tracker::new(config.noise_m);
    let mut flight = SimFlight {
        chunks: Vec::new(),
        received: Vec::new(),
        sent: 0,
    };

    let mut now_ms = 0;
    let mut stop_ms = None;
    while stop_ms.is_none_or(|stop| now_ms <= stop) {
        if now_ms % PACKET_INTERVAL_MS == 0 {
            let packet = tracker.packet(now_ms, &rocket, &mut gps_rng);
            flight.sent += 1;

            let (rssi_dbm, snr_qdb) = signal(&rocket, &mut radio_rng);
            let lost = radio_rng.uniform() < config.loss;
            let split = radio_rng.uniform();
            if !lost {
                let telemetry = Telemetry {
                    packet,
                    rssi_dbm,
                    snr_qdb,
                };
                flight.received.push(telemetry);
                push_chunks(&mut flight.chunks, now_ms, &telemetry, split);
            }
        }
        now_ms += STEP_MS;
        rocket.step(now_ms);
        if rocket.phase == Phase::Landed && stop_ms.is_none() {
            stop_ms = Some(now_ms + AFTER_LANDING_MS);
        }
    }
    Ok(flight)
}

/// Serial reads don't line up with frames, so cut each frame in two.
fn push_chunks(chunks: &mut Vec<Chunk>, now_ms: u32, telemetry: &Telemetry, split: f64) {
    let mut head = frame::encode(&Message::Telemetry(*telemetry));
    let tail = head.split_off((split * head.len() as f64) as usize);
    for (delay_ms, bytes) in [(60, head), (63, tail)] {
        if !bytes.is_empty() {
            chunks.push(Chunk {
                ms_since_start: now_ms + delay_ms,
                bytes,
            });
        }
    }
}

/// True position and velocity: metres east, north and up from the pad.
struct Rocket {
    position: [f64; 3],
    velocity: [f64; 3],
    phase: Phase,
    launch_direction: [f64; 3],
    wind_10m: [f64; 2],
}

impl Rocket {
    fn new(wind_ms: f64, rng: &mut Rng) -> Self {
        let wind_to = rng.uniform() * TAU;
        let lean = rng.uniform() * TAU;
        let tilt = LAUNCH_TILT_RAD;
        Self {
            position: [0.0; 3],
            velocity: [0.0; 3],
            phase: Phase::Pad,
            launch_direction: [tilt.sin() * lean.sin(), tilt.sin() * lean.cos(), tilt.cos()],
            wind_10m: [wind_ms * wind_to.sin(), wind_ms * wind_to.cos()],
        }
    }

    fn step(&mut self, now_ms: u32) {
        let dt = f64::from(STEP_MS) / 1000.0;
        self.phase = match self.phase {
            Phase::Pad if now_ms > LAUNCH_MS => Phase::Boost,
            Phase::Boost if now_ms > LAUNCH_MS + BOOST_MS => Phase::Coast,
            Phase::Coast if self.velocity[2] <= 0.0 => Phase::Descent,
            Phase::Descent if self.position[2] <= 0.0 => Phase::Landed,
            same => same,
        };
        let acceleration = match self.phase {
            Phase::Pad => return,
            Phase::Landed => {
                self.position[2] = 0.0;
                self.velocity = [0.0; 3];
                return;
            }
            Phase::Boost => self.launch_direction.map(|d| d * BOOST_ACCELERATION),
            Phase::Coast => {
                let speed = self.velocity.iter().map(|v| v * v).sum::<f64>().sqrt();
                let [e, n, u] = self.velocity.map(|v| -DRAG_PER_M * speed * v);
                [e, n, u - GRAVITY]
            }
            // Under a parachute the velocity settles within a second or two:
            // horizontally to the wind, vertically to the parachute's rate.
            Phase::Descent => {
                let height = self.position[2];
                let gain = (height.max(10.0) / 10.0).powf(1.0 / 7.0);
                let rate = if height > MAIN_DEPLOY_AGL_M {
                    DROGUE_RATE
                } else {
                    MAIN_RATE
                };
                [
                    (self.wind_10m[0] * gain - self.velocity[0]) / 2.0,
                    (self.wind_10m[1] * gain - self.velocity[1]) / 2.0,
                    -rate - self.velocity[2],
                ]
            }
        };
        for ((position, velocity), a) in self
            .position
            .iter_mut()
            .zip(&mut self.velocity)
            .zip(acceleration)
        {
            *velocity += a * dt;
            *position += *velocity * dt;
        }
    }
}

/// The flight unit: turns the true state into packets.
struct Tracker {
    noise_m: f64,
    seq: u16,
    /// The last valid fix, repeated while there is no new one.
    last: FlightPacket,
}

impl Tracker {
    fn new(noise_m: f64) -> Self {
        Self {
            noise_m,
            seq: 0,
            last: FlightPacket {
                unit_id: UNIT_ID,
                seq: 0,
                tow_ms: None,
                lat_e7: 0,
                lon_e7: 0,
                alt_m: 0,
                descent_cms: 0,
                fix: FixType::None,
                sats: 0,
                battery_mv: 0,
                phase: Phase::Pad,
            },
        }
    }

    fn packet(&mut self, now_ms: u32, rocket: &Rocket, rng: &mut Rng) -> FlightPacket {
        let errors = [rng.normal(), rng.normal(), rng.normal(), rng.normal()];
        let sats = 9 + (rng.uniform() * 6.0) as u8;

        // `as` on floats saturates, which is what the format asks for.
        let has_fix = now_ms >= FIRST_FIX_MS && !(LAUNCH_MS..GPS_BACK_MS).contains(&now_ms);
        if has_fix {
            let east = rocket.position[0] + errors[0] * self.noise_m;
            let north = rocket.position[1] + errors[1] * self.noise_m;
            // GPS is roughly 1.5 times worse vertically.
            let up = rocket.position[2] + errors[2] * self.noise_m * 1.5;
            let descent = -rocket.velocity[2] + errors[3] * 0.1;

            let metres_per_degree = EARTH_RADIUS_M * PI / 180.0;
            let lat = SITE_LAT + north / metres_per_degree;
            let lon = SITE_LON + east / (metres_per_degree * SITE_LAT.to_radians().cos());

            self.last.tow_ms = Some(318_000_000 + now_ms);
            self.last.lat_e7 = (lat * 1e7).round() as i32;
            self.last.lon_e7 = (lon * 1e7).round() as i32;
            self.last.alt_m = (SITE_ELEVATION_M + up).round() as i16;
            self.last.descent_cms = (descent * 100.0).round() as i16;
        }
        self.last.fix = if has_fix {
            FixType::Fix3D
        } else {
            FixType::None
        };
        self.last.sats = if has_fix { sats } else { 0 };
        self.last.battery_mv = 4100 - (now_ms / 2000) as u16;
        self.last.phase = rocket.phase;
        self.last.seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        self.last
    }
}

/// Plausible RSSI (dBm) and SNR (quarter dB): free-space falloff plus fading.
fn signal(rocket: &Rocket, rng: &mut Rng) -> (i16, i8) {
    let distance = rocket.position.iter().map(|p| p * p).sum::<f64>().sqrt();
    let rssi = -45.0 - 20.0 * (distance.max(10.0) / 10.0).log10() + rng.normal() * 2.0;
    let snr = (rssi + 110.0).clamp(-20.0, 9.0) + rng.normal() * 0.5;
    (rssi.round() as i16, (snr * 4.0).round() as i8)
}

/// SplitMix64. Good enough for a simulator and saves a dependency.
struct Rng(u64);

impl Rng {
    fn new(seed: u64, stream: u64) -> Self {
        // Hash the seed first, so nearby seeds and streams are unrelated.
        let mut rng = Self(seed);
        let hashed = rng.next();
        Self(hashed ^ stream.wrapping_mul(0xD6E8_FEB8_6659_FD93))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0 inclusive to 1 exclusive.
    fn uniform(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Mean 0, standard deviation 1 (Box-Muller).
    fn normal(&mut self) -> f64 {
        let radius = (-2.0 * (1.0 - self.uniform()).ln()).sqrt();
        radius * (TAU * self.uniform()).cos()
    }
}

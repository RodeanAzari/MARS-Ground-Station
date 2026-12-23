# Progress — updated 2026-12-23

Rewrite this file as work moves on; don't append to it. The specification is
`MARS_Ground_Station_Spec.md`. Work one milestone at a time, then stop, show the
acceptance checks and wait for the owner.

## Current position

Milestone 5 (landing estimator, spec section 9) is about half done.
Milestones 1 to 4 are built and committed.

| # | Milestone | State |
| --- | --- | --- |
| 1 | Packet, frame, simulator, raw log | Done |
| 2 | Replay, flight state, text format | Done |
| 3 | Serial, dashboard, go/no-go | Done; not tried on real hardware |
| 4 | Map, alarms, export | Done, except the check in Google Earth |
| 5 | Landing estimator | In progress |
| 6 | Real receiver, frequency control | Not started; needs the tripod receiver |
| 7 | Release builds, README, handover | Not started |

## Milestone 5: what exists

Commit 2a79c9a (WIP). Nothing in the app switches the estimator on yet.

- `crates/mars-core/src/estimator/`: `mod.rs` (shared prediction and noise
  constants), `line_fit.rs`, `kalman.rs`
- `crates/mars-core/src/bench.rs`: compares both on identical flights
- `sim.rs`: `simulate_in` with `Conditions` (turning wind, gusts, thin air,
  parachute rates), and the true landing point in `SimFlight`
- `Session.landing`: `None` means off

First results, **simulation only, before tuning**, 1000 flights (seeds 10000 to
10999), main parachute values known. Errors are median / 95th percentile.

| Before landing | Line fit | Kalman | Inside the "95 %" area (line fit / Kalman) |
| --- | --- | --- | --- |
| 60 s | 152 / 405 m | 157 / 417 m | 67.7 % / 67.7 % |
| 30 s | 46 / 123 m | 48 / 127 m | 89.4 % / 89.5 % |
| 10 s | 16 / 39 m | 16 / 37 m | 92.6 % / 93.9 % |

Without the main parachute values the area holds only about 31 % at 60 s.

## Next steps, in order

1. Tune the constants in `estimator/mod.rs` until the area holds about 95 % at
   60, 30 and 10 s. Measure with
   `cargo run --release -p mars-core --example tune` (about 40 s; use fewer
   seeds per try). Tune on seeds from 10000 up and report on seeds 1 to 200,
   which have not been used. Single-stage mode needs a larger area or a clear
   warning.
2. Unit tests for both estimators, then injected bugs to prove the tests work.
3. `mars bench-estimator --runs 200`, then delete `examples/tune.rs`.
4. Connect it: `mars.toml` (`main_deploy_agl_m`, `main_descent_rate_ms`, method
   or off), LANDING area on the dashboard with its age, KML polygon, and
   `export --landing LAT,LON` with the prediction error. `simulate` should use
   the simulator's own parachute values, not `mars.toml`.
5. Write `docs/landing-estimator.md`, labelled as simulation results. Default to
   the more accurate method; if the Kalman filter doesn't win, keep the line fit
   and say so.

## Verified state

On 2026-12-23, Windows only: 128 tests pass, and `cargo fmt --check` and
`cargo clippy --all-targets -- -D warnings` are clean.

Not verified:

- Real serial hardware, including the Feather prototype
- macOS and Linux: `.github/workflows/ci.yml` has never run (no git remote)
- Google Earth following a flight: run `cargo run -- simulate --speed 5` and
  open `map-simulation\open_me.kml`
- OpenRocket or RocketPy trajectories: none in the project yet

## Decisions the specification does not contain

- Log names use UTC. Simulated logs go to `logs-simulation`, and live, replay
  and simulation each have their own map folder.
- Altitude, descent rate, position and bearing are marked `OLD` without a
  current fix, until the firmware author says whether the descent rate is live.
- If `unit_id` is not set, the app follows the first tracker it hears.
- The signal check does not count towards GO until `min_rssi_dbm` is set.
- An export without a tripod position in `mars.toml` uses the pad average.

## Waiting on others

- Recovery sub-team: main parachute deployment height and descent rate
- Firmware author: is the descent rate live or repeated when the fix is lost?
- Receiver firmware author: send one `0x00` at startup
- The other open questions are in section 12 of the specification

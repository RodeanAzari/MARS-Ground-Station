# Progress — updated 2026-12-23

Rewrite this file as work moves on; don't append to it. The specification is
`MARS_Ground_Station_Spec.md` (local only, not in git). Work one milestone at a time, then stop, show the
acceptance checks and wait for the owner.

## Current position

Milestones 1 to 5 are built and committed. The owner accepted milestone 5 on
2026-12-23. Milestone 7 is built and waits for the test on a clean laptop;
milestone 6 waits for the tripod receiver.

| # | Milestone | State |
| --- | --- | --- |
| 1 | Packet, frame, simulator, raw log | Done |
| 2 | Replay, flight state, text format | Done |
| 3 | Serial, dashboard, go/no-go | Done; not tried on real hardware |
| 4 | Map, alarms, export | Done, except the check in Google Earth |
| 5 | Landing estimator | Done; results in `docs/landing-estimator.md` |
| 6 | Real receiver, frequency control | Not started; needs the tripod receiver |
| 7 | Release builds, README, handover | v0.1.0 released; not tried on a clean laptop |

## Next steps

1. A teammate installs the Windows zip of release v0.1.0 on a laptop without Rust,
   following only the README. Fix whatever they stumble over.
2. Milestone 6 when the tripod receiver is available.
3. When there is an OpenRocket or RocketPy trajectory: feed it through the
   estimator, as section 9 asks. The simulator is the only source so far.

## Verified state

On 2026-12-24: tests, `cargo fmt --check` and `cargo clippy` pass on Windows,
macOS and Linux in GitHub's CI (https://github.com/RodeanAzari/MARS-Ground-Station).

Not verified:

- Real serial hardware, including the Feather prototype
- macOS and Linux beyond the automatic tests: nobody has used the app there
- The macOS files of release v0.1.0: built, but never run. The Windows and Linux
  files were run with a simulated flight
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
- The landing area has a `[landing] method` setting: `line_fit` (default),
  `kalman` or `off`. `simulate` uses the simulator's own parachute values.
- Without the main parachute values the landing area is shown with a warning,
  not enlarged.

## Waiting on others

- Recovery sub-team: main parachute deployment height and descent rate
- Firmware author: is the descent rate live or repeated when the fix is lost?
- Receiver firmware author: send one `0x00` at startup
- The other open questions are in section 12 of the specification

# Handover guide

For whoever maintains the ground station next. You need basic Rust. The README
explains how to use the program, and `MARS_Ground_Station_Spec.md` (not
published, ask the team for it) says what it must do and why.

## How data flows

```
serial port, replay or simulator    mars-app/src/source.rs   (own thread)
  -> raw log, before anything else  mars-core/src/rawlog.rs
  -> decoder                        frame.rs, packet.rs, text.rs
  -> flight state                   state.rs
  -> dashboard, go/no-go, alarms, map, landing area, export
```

`mars-core/src/session.rs` joins decoder, state and landing prediction. Live
reception, replay, simulation and export all go through it.

| Folder | What is in it |
| --- | --- |
| `crates/mars-core` | All logic. No terminal, no serial port, no clock |
| `crates/mars-app` | The `mars` program: commands, serial thread, dashboard, files |
| `testdata/golden_packets.json` | Example packets shared with the firmware |

## Decisions that should stay

- **Record first, decode second.** If the decoder has a bug, the flight can
  still be decoded later from the log.
- **The serial thread never waits for the screen.** A slow terminal must not
  cost data.
- **Time is passed into the core.** It never reads the clock, so a replay gives
  exactly the same result as the flight, and tests need no waiting.
- **Missing is `--`, never zero**, and missing is never GO.
- **Packet age and fix age are separate.** The first tells whether the radio
  link is down, the second whether GPS is lost. The tracker repeats its last
  position when it loses GPS, so packets alone don't prove a position is new.
- **Nothing depends on the landing prediction.** It can be switched off.
- **Input never crashes the program.** `unwrap`, `expect` and `panic` are
  refused by clippy outside tests, and `unsafe` is forbidden.

## Common changes

| To change | Do this |
| --- | --- |
| Packet format | `packet.rs`, `testdata/golden_packets.json` and `docs/packet-format.md` in one commit, together with the firmware author. Old logs hold the old format: raise the version byte and keep decoding both |
| A setting in `mars.toml` | `mars-app/src/config.rs` and `mars.example.toml` |
| A go/no-go check or alarm | `gonogo.rs`, `alarms.rs` |
| The dashboard | `mars-app/src/dashboard.rs`. It must fit 80 x 24; tests draw it at that size |
| Landing prediction | `estimator/`. Read `docs/landing-estimator.md`, and run `mars bench-estimator` before and after |

A recorded flight is the best test case. `mars replay` shows what the changed
program makes of it.

## Before every commit

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`.github/workflows/ci.yml` runs the same on Windows, macOS and Linux after every
push. It uses the newest Rust, so it can report lints that your version does not
know yet.

## Make a release

1. Set `version` in `Cargo.toml` and run `cargo build`, which updates
   `Cargo.lock`. Commit both.
2. Windows only, without GitHub:
   `powershell -ExecutionPolicy Bypass -File scripts\package.ps1`.
   The zip is in `dist`.
3. All systems, with GitHub: push a tag such as `v0.1.0`.
   `.github/workflows/release.yml` builds and publishes everything. If a macOS
   job is cancelled because GitHub has no free machine, rerun the failed jobs.
4. Try the zip on a laptop without Rust, following the README.

`.cargo/config.toml` builds the C runtime into `mars.exe`. Without it the program
does not start on a laptop that lacks `vcruntime140.dll`. Your own laptop has that
file, so you would not notice.

## Still open

- `mars live` has not met real hardware. The first test should be the Feather
  prototype with `--format text`, then the tripod receiver.
- Setting the receiver's frequency (section 8.5 of the specification) is not
  built. The messages for it exist in `packet.rs`.
- Several format details still need the team's agreement: section 12 of the
  specification, and the items marked * in `docs/packet-format.md`.

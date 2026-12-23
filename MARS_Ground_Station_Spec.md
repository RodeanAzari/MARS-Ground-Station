# MARS Ground Station: Build Specification

Build brief for a Rust desktop app, written 22 December 2026 from the MARS tracker design doc. It is self-contained: hand this one file to the build session.

**How to read the labels**

- **[FIXED]** comes from the design doc or the competition rules. Don't change it without asking me.
- **[PROPOSED]** fills a gap the design doc left open. Build to it, but keep it easy to change. Section 12 lists what still needs the team's agreement.

## 1. Instructions for the build session

1. Work through the milestones in section 11 in order. Stop at the end of each one, show the acceptance checks passing, and wait for me before starting the next.
2. At each stop, explain the main design choices in plain language. I need to be able to maintain this code and explain it myself.
3. Commit in small steps with clear messages.
4. Never invent telemetry. A value the tracker did not send is shown as `--`, never as zero.
5. Don't add features that aren't in this document. Suggest them instead.
6. If the spec contradicts itself or the hardware, stop and ask.

Start with milestone 1. It needs no hardware.

## 2. What we are building

MARS is a student-built GPS tracker for a rocket flying at Launch Canada (WE Rocketry, avionics sub-team). A **flight unit** in the rocket transmits its position every 2 s on 915 MHz LoRa. A **tripod receiver** hears it and passes each packet over USB to a laptop. **This app runs on that laptop.**

```
Flight unit --915 MHz LoRa--> Tripod receiver --USB serial--> THIS APP
                                              <--set frequency--
```

The app must:

- log every byte received, before anything tries to interpret it
- decode and validate packets, and count lost ones
- show a live terminal dashboard, a pad go/no-go screen and alarms
- write a live map file
- predict the landing area during descent
- replay any recorded flight through the same code
- export CSV and plots for the team's technical report

**Out of scope:** flight firmware, receiver firmware, the recovery handheld (it runs its own firmware), any command to the flight unit (the radio link is one-way), and a graphical front end (possible later, so keep the core library free of UI code).

### Conditions of use

- Outdoors at a launch site, in sunlight, probably with **no internet**. Nothing may need a network at run time.
- One chance to get it right. The app must not crash on bad data, an unplugged cable or a full disk.
- Development is on Windows (the board shows up as `COM3` or similar). It must also build on macOS and Linux.

## 3. Rules and requirements that shape the app

Rule numbers are from the Launch Canada DTEG R4. Check for a newer revision before competition.

| Source | Requirement | What it means here |
| --- | --- | --- |
| R6.10.2 | SRAD GPS transmits every 2 s | Expect 0.5 packets per second |
| R6.4.3 | Telemetry gives at least altitude, coordinates and descent rate | These three are always visible |
| R6.5.1 | Frequency can be changed on site | The app sets the tripod receiver's frequency |
| R6.10.3 | Range test to 120 % of simulated apogee | Per-packet RSSI, SNR and loss must be exportable |
| 6.13 | The tracker must be shown working before launch | Go/no-go screen |
| SYS-04 | Receive, interpret, display and record | The whole app |
| SYS-11 | Preserve received data for post-flight review | Raw log |
| SYS-12 | Document test evidence | Report export |

## 4. Architecture

```
                 +--> Raw log (written first)
Byte source -----+
(serial, replay, |
 simulator)      +--> Decoder --> Parser --> Flight state --+--> Dashboard, go/no-go
                                                 |          +--> Alarms
                                                 v          +--> Live map file
                                         Landing estimator -+--> Report export
```

**[FIXED] The raw log comes before the decoder.** If the decoder has a bug, the flight is still recoverable, and every recorded flight becomes a test case. Replay feeds logged bytes into the same decoder a live flight uses.

**[FIXED] The core is a library with no UI code.** [PROPOSED] workspace layout:

```
mars-ground/
  Cargo.toml                 workspace
  crates/
    mars-core/               library: no terminal, no serial port
      src/frame.rs           COBS, CRC, stream splitting
      src/packet.rs          24-byte packet, control messages
      src/text.rs            prototype text format
      src/rawlog.rs          log writer and reader
      src/state.rs           loss counting, fix age, flight state
      src/estimator/         line fit, Kalman filter, landing area
      src/alarms.rs, gonogo.rs, geo.rs, kml.rs, export.rs, sim.rs
    mars-app/                binary `mars`: CLI, serial thread, ratatui screens
  testdata/golden_packets.json
  docs/packet-format.md
```

### Threads

- **Reader thread:** owns the serial port, writes to the raw log, then sends the bytes over a channel. It never waits on the UI. If the UI stalls, logging continues.
- **Main thread:** decoding, state and drawing, at about 10 redraws per second so packet age counts up smoothly.
- Plain threads and `std::sync::mpsc` are enough at this data rate. Don't add an async runtime.

### Time

- Pass time into the core as an argument. The core never reads the clock itself; otherwise replay and tests can't be deterministic.
- Use a monotonic clock for ages and timeouts. Record wall-clock time once, in the log header.

### Dependencies

Versions current on 22 December 2026. These were compiled together on Rust 1.97.

| Crate | Version | Use |
| --- | --- | --- |
| `ratatui` | 0.30 | Dashboard. Needs Rust 1.88+. Use its re-exported `ratatui::crossterm` rather than adding a second copy |
| `serialport` | 4.10 | USB serial. Set `default-features = false` to avoid needing libudev on Linux |
| `cobs` | 0.5 | COBS framing |
| `crc` | 3.4 | CRC-16 |
| `clap` (derive) | 4.6 | Command line |
| `serde`, `serde_json`, `toml` | 1, 1, 1 | Config, test vectors |
| `thiserror` (core), `anyhow` (app) | 2, 1 | Errors |
| `csv`, `plotters` | 1.4, 0.3 | Export. `plotters` with only `svg_backend` and `line_series` needs no system fonts library |
| `proptest` | 1.12 | Property tests (dev only) |

The estimator needs only small fixed-size matrices, so it doesn't need a linear algebra crate.

## 5. Packet and frame format

**[PROPOSED] All multi-byte values are little-endian**, which is native to the STM32, the Feather and the laptop. The design doc never fixed a byte order.

### 5.1 Flight packet: 24 bytes

Field order and sizes are **[FIXED]**. Encodings marked * are **[PROPOSED]**.

| Offset | Field | Type | Meaning |
| --- | --- | --- | --- |
| 0 | Format version | u8 | 1* |
| 1 | Unit ID | u8 | Identifies our tracker |
| 2 | Sequence | u16 | +1 per packet, wraps 65535 to 0 |
| 4 | GNSS time of week | u32 | Milliseconds, **time of the last valid fix***. `0xFFFFFFFF` means no fix since power-on* |
| 8 | Latitude | i32 | Degrees x 10^7 |
| 12 | Longitude | i32 | Degrees x 10^7 |
| 16 | Altitude | i16* | Metres above mean sea level |
| 18 | Descent rate | i16 | cm/s, **positive is down*** |
| 20 | Fix and satellites | u8 | Top 2 bits fix type, low 6 bits satellite count* |
| 21 | Battery | u16 | Millivolts |
| 23 | Flight phase | u8 | 0 pad, 1 boost, 2 coast, 3 descent, 4 landed* |

- **Fix type***: 0 none, 1 dead reckoning only, 2 2D, 3 3D (the u-blox numbering). Only 2 and 3 count as a valid fix, and only 3 has a trustworthy altitude.
- **When the fix is lost***, the tracker keeps transmitting with fix type 0 and repeats the last known position and its time.
- **Descent rate saturates.** i16 cm/s tops out at about 327 m/s, which a fast boost can exceed. -32768 and 32767 mean "at least this fast"; show them as such.
- **Never cast these bytes onto a struct.** The battery field sits at an odd offset. Decode field by field with `from_le_bytes`.

### 5.2 USB frame

The receiver adds signal strength to each packet, then frames it:

```
body    = type (1) + payload (n)
frame   = COBS( body + CRC16(body) as little-endian ) + 0x00
```

- **[FIXED]** COBS framing with a CRC-16. `0x00` appears only as the end marker, so the decoder can always resynchronise at the next `0x00`.
- **[PROPOSED]** CRC-16/IBM-3740 (also called CCITT-FALSE): polynomial 0x1021, initial value 0xFFFF, no reflection, no final XOR. In the `crc` crate: `CRC_16_IBM_3740`. Check value for `"123456789"`: `0x29B1`.
- **[PROPOSED]** The type byte. The design doc has none, but the app needs to tell telemetry from replies.

| Type | Direction | Payload |
| --- | --- | --- |
| `0x01` telemetry | receiver to app | 24-byte packet, RSSI i16 (dBm), SNR i8 (quarter dB, so 29 = 7.25 dB) |
| `0x02` status | receiver to app | request type u8, result u8 (0 ok, 1 out of range, 2 radio error), current frequency u32 (Hz) |
| `0x10` set frequency | app to receiver | frequency u32 (Hz) |
| `0x11` get status | app to receiver | empty |

A telemetry frame is 32 bytes on the wire, including the end marker.

### 5.3 Decoder behaviour

- Serial reads don't line up with frames. Buffer bytes and split on `0x00`; ignore empty frames.
- If 256 bytes arrive without a `0x00`, discard the buffer and count one framing error.
- The first partial frame after connecting is expected. Don't report it as an error.
- Return a typed error for each failure: COBS, CRC, wrong length, unknown type, unsupported version. Count each kind.
- A packet from a different unit ID is counted and logged, but never updates the rocket's position. Other teams will be transmitting.
- Check ranges after decoding: latitude within 90 degrees, longitude within 180, phase 0 to 4. Reject the packet otherwise.

### 5.4 Prototype text format

Our breadboard prototype (two Adafruit Feather M0 boards with RFM95 radios) sends plain text lines at 115200 baud:

```
seq,fixType,satellites,latitude,longitude,altitude_m,RSSI=-57.00,SNR=9.50
42,3,14,48.4758000,-81.3305000,1250.0,RSSI=-57.00,SNR=9.50
```

- Support this with `--format text`, so the app can be tried on real hardware before the binary firmware exists.
- It also prints lines such as `Radio OK` and `CRC error`. Show them as receiver messages, not decode failures.
- It has no battery, descent rate, GNSS time, unit ID or phase. Those fields are `Option` in the shared telemetry type.
- With fix type 0, the coordinates are meaningless (usually 0,0). Don't plot them.
- **The Feather waits for DTR before it runs.** Open the port with `dtr_on_open(true)`, or it will look dead.
- I have not confirmed that the prototype link works end to end yet.

## 6. Raw log

**[PROPOSED]** format, extension `.marslog`:

```
header:  "MARSLOG1" (8 bytes) | start time, Unix ms (i64) | stream format u8 (0 binary, 1 text)
record:  ms since start (u32) | length (u16) | bytes exactly as read from the port
```

All integers little-endian.

- Start a new file for each session, named `YYYY-MM-DD_HHMMSS.marslog`. Never overwrite or append to an old one.
- Write each chunk **before** sending it to the decoder. Then call `sync_data()`, so a power cut loses at most the last read. At one packet every 2 s the cost is negligible.
- **The reader must accept a log cut off mid-record.** Use everything before the cut and warn.
- If the disk write fails, show a permanent red banner, keep running and keep retrying. Never exit.
- Log bytes that fail to decode too. They are the ones you will want to look at.

**Replay** supports real-time, faster (`--speed 10`) and as fast as possible. It uses the recorded times, so ages and alarms behave as they did live. Replay must be clearly marked on screen so nobody mistakes it for a live flight.

## 7. Flight state

### Packet loss

- Lost packets = gaps in the sequence number, using wrapping u16 arithmetic.
- A repeated sequence number is a duplicate: count it, don't treat it as a gap.
- A forward jump of more than 1000, or a jump backwards, means the tracker restarted (or a very long dropout). Start a new count and show a notice. Don't report thousands of lost packets.
- Show both overall loss and loss over the last 30 packets.

### Two different ages, both always visible

- **Packet age:** time since any valid packet arrived. High means the radio link is down.
- **Fix age:** time since the position last actually updated. High means the GPS is lost even though the radio still works.

Compute fix age from **when the app last saw the GNSS time change**, not by comparing GNSS time with the laptop clock. The laptop clock may be wrong with no internet, and GPS time differs from UTC by leap seconds.

### Position

- Bearing and distance from the tripod, by great-circle formula.
- The tripod has no GPS. Its location comes from the config file or a key press that uses the average of the rocket's position on the pad.
- **Altitude is above sea level, not above ground.** Height above ground needs the site elevation, from the config or the pad average. Label every altitude as MSL or AGL.

## 8. Features

### 8.1 Dashboard

Ratatui, numbers rather than a map. Readable in sunlight: high contrast, large blocks, and never colour alone (always a word too). Must fit an 80 x 24 terminal.

```
+ MARS ------------- LIVE  COM3  915.000 MHz ---------- LOG OK --+
| ALTITUDE   1250 m MSL    955 m AGL   | PHASE      DESCENT      |
| DESCENT    18.3 m/s                  | FIX        3D  14 sats  |
| POSITION   48.4758000, -81.3305000   | FIX AGE    0.8 s        |
| BEARING    214 deg    DIST  2.31 km  | PACKET AGE 0.8 s        |
+--------------------------------------+-------------------------+
| RSSI -97 dBm   SNR 7.3 dB   LOSS 1.2 % (last 30: 0.0 %)        |
| BATTERY 3.91 V             altitude and RSSI sparklines        |
+ LANDING ------------------------------------------------------ +
| 48.4712000, -81.3391000   95 % radius 180 m   in 52 s          |
+ ALARMS: none ---------------------------------------------------+
  [g] go/no-go  [f] frequency  [t] set tripod  [m] mute  [q] quit
```

The numbers above are only an example. After packets stop, keep the last position on screen with its age. It is what the recovery team needs most. Quitting while packets are arriving asks for confirmation. Restore the terminal on exit and on panic.

### 8.2 Go/no-go screen

One line per check, each `GO`, `NO-GO` or `UNKNOWN`. The overall result is GO only if every line is GO. **Missing data is UNKNOWN, never GO.** Limits are **[PROPOSED]** and configurable:

| Check | GO when |
| --- | --- |
| Fix | 3D |
| Satellites | 6 or more |
| Fix age | under 5 s |
| Packet age | under 5 s |
| Loss, last 30 packets | 10 % or less, with 30 packets received |
| Battery | 3.90 V or more |
| Signal | Shown; limit set after the range test |
| Raw log | Writing without errors |
| Unit ID | Matches the config |
| Tripod position and site elevation | Set |

### 8.3 Alarms

| Alarm | Trigger |
| --- | --- |
| Packet age | over 10 s **[FIXED]** |
| Fix lost | fix type 0 or 1, or fix age over 10 s |
| Low battery | under 3.50 V **[PROPOSED]**. The tracker stops transmitting at about 3.4 V |
| Log write failure | any |
| Serial disconnected | port lost |

Show a banner and ring the terminal bell once when an alarm starts. Muting silences the bell but never hides the banner. Avoid flicker near a limit: require the condition to clear by a small margin before the alarm ends.

If the USB cable is unplugged, keep the session and the log open and reconnect automatically.

### 8.4 Live map file

- Write `live.kml` on each packet: the track, the current position, the tripod, and the landing area as a polygon.
- Also write a small `open_me.kml` once, containing a NetworkLink that reloads `live.kml` every 2 s. Google Earth Pro doesn't reload a plain KML by itself.
- Write to a temporary file, then rename, so the map never reads half a file.
- KML coordinates are **longitude,latitude,altitude**, in that order.
- Google Earth shows only imagery it has already cached when offline. Put a reminder in the README to load the launch site beforehand.

### 8.5 Receiver frequency

- Accept 902 to 928 MHz only, and require the channel's full bandwidth to fit inside. Launch Canada assigns our channel, so never pick one automatically.
- Ask for confirmation, showing the old and new values. Warn that **this changes only the receiver**; the flight unit must be changed separately or the link is lost.
- Wait for the status reply. If none arrives in 2 s, say it failed. Never show a frequency the receiver hasn't confirmed.
- Not available in text mode or replay.

### 8.6 Report export

`mars export <log> --out <folder>` writes:

- `packets.csv`: every decoded packet, receive time, RSSI, SNR and derived values
- `summary.json`: packets received and lost, loss by phase, maximum altitude, maximum distance with a packet received, minimum battery, duration, error counts, and landing prediction error if the true landing point is given
- SVG plots: altitude, descent rate, RSSI and SNR against distance, battery, ground track

The file format of the log, not the config, decides how it is read.

## 9. Landing estimator

Runs **during descent only [FIXED]**. Nothing else may depend on it: if it fails or is switched off, everything else works. Each prediction is an **area, not a point [FIXED]**.

### Model

Work in local east, north and up metres around the tripod. Under a parachute the rocket drifts with the wind, so assume constant horizontal velocity:

```
time to ground = height above landing ground / descent rate
landing point  = current position + horizontal velocity x time to ground
```

**Two parachute stages matter.** Under the drogue, the rocket falls fast, and then the main parachute slows it down. Predicting from the current speed alone gives a landing far too early while above main deployment height. Take `main_deploy_agl_m` and `main_descent_rate_ms` from the config and add the two parts. If they aren't set, predict from the current rate and show "single-stage estimate".

### Two methods, compared [FIXED]

1. **Line fit:** least squares through the last five valid fixes.
2. **Kalman filter:** position and velocity on each axis (constant velocity, with process noise for changing wind). Skip the update when a packet is lost, and let the uncertainty grow. Ignore repeated fixes with the same GNSS time; they aren't new measurements.

Put both behind one trait. Default to whichever is more accurate in testing. If the Kalman filter doesn't beat the line fit, say so and keep the simple one.

### Landing area

- Derive the radius from the uncertainty in position, velocity and time to ground.
- **Check it is honest.** On simulated flights, the true landing point should fall inside the "95 %" area about 95 % of the time. Report the real figure and tune the noise settings until it is close.
- Show nothing until there are at least three valid descent fixes, or if the descent rate is under 1 m/s.
- After the last packet, keep the final prediction on screen with its age.

### Test data and results to record

Use the built-in simulator first, then CSV trajectories exported from OpenRocket or RocketPy, with GPS noise and packet loss added. Vary wind, wind changes with height, noise (2 to 5 m) and loss (0 to 40 %) over at least 200 seeded runs.

Record for both methods: median and 95th percentile landing error in metres, at 60 s, 30 s and 10 s before landing, plus how often the true point was inside the area. Label these as simulation results.

## 10. Command line, config and tests

```
mars ports                                   list serial ports
mars live --port COM3 [--format binary|text]
mars replay flight.marslog [--speed 10]
mars simulate [--seed 1] [--loss 0.1] [--noise 3] [--wind 6]
mars export flight.marslog --out report/
mars bench-estimator --runs 200              compare the two estimators
```

`simulate` produces real encoded bytes and feeds them through the whole pipeline, including the raw log. It includes boost with a GPS dropout, coast, drogue, main and landing. The same seed gives the same flight.

`mars.toml`, all values optional. A missing file isn't an error:

```toml
[site]
# tripod_lat, tripod_lon, elevation_m : set these at the launch site
[tracker]
# unit_id, main_deploy_agl_m, main_descent_rate_ms : from the team
[alarms]
packet_age_s = 10
battery_low_v = 3.50
[gonogo]
min_sats = 6
battery_min_v = 3.90
```

### Required tests

- Every golden vector in section 13, decoding **and** re-encoding.
- **The decoder never panics** on arbitrary bytes, and still decodes a good frame that follows garbage (`proptest`).
- The same byte stream gives the same packets however it is split into chunks.
- Sequence wrap, duplicate, restart and gap.
- A log cut at every possible byte length still opens.
- Replaying a simulated flight gives exactly the same decoded packets as the live run.
- Go/no-go with each field missing gives UNKNOWN.
- Fix age keeps rising while packets arrive with fix type 0.

Quality bar: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` all pass. No `unwrap` or `expect` on anything from the port, a file or the user. No `unsafe`. Run these in CI on Windows, macOS and Linux.

## 11. Milestones

| # | Build | Done when |
| --- | --- | --- |
| 1 | Workspace, packet, frame, simulator, raw log | Golden vectors and property tests pass; `simulate` writes a log |
| 2 | Replay, flight state, text format | A replay gives the same packets as the original run; a text sample decodes |
| 3 | Serial input, dashboard, go/no-go | A simulated flight runs start to finish at 80 x 24; `live --format text` is ready to try on the prototype |
| 4 | Map file, alarms, export | Google Earth follows a simulated flight; the export is complete |
| 5 | Landing estimator | Both methods compared over 200 runs, with the results written up |
| 6 | Real tripod receiver, frequency control | One-hour soak test with no crash; unplug and reconnect works; frequency change confirmed |
| 7 | Release builds, README, handover guide | A teammate runs it on a clean laptop by following the README |

The estimator is the most likely step to overrun. If time runs short, do milestone 6 first.

## 12. Open questions for the team

Build with the proposed answer, but don't treat these as settled.

| Question | Proposed | Who decides |
| --- | --- | --- |
| Byte order | Little-endian | Firmware author |
| CRC type | CRC-16/IBM-3740 | Firmware author |
| Frame type byte and control messages | As in 5.2 | Receiver firmware author |
| Fix-lost behaviour, "never had a fix" value | As in 5.1 | Firmware author |
| Fix bit layout, phase numbers, descent sign | As in 5.1 | Firmware author |
| SNR unit | Quarter dB | Receiver firmware author |
| Our unit ID and channel | None | Launch Canada and team lead |
| Main deployment height and descent rate | None | Recovery sub-team |
| Who else will maintain the Rust code | None | Team |

## 13. Golden test vectors

Save as `testdata/golden_packets.json`. The firmware's tests must use the same file. Any format change updates this file and `docs/packet-format.md` in the same commit.

`packet_hex` is the 24 bytes sent over the radio. `usb_frame_hex` is the full frame on USB, including the final `00`. These were generated in Python and checked separately in Rust with the `cobs` and `crc` crates. They have not been checked against real firmware, which doesn't exist yet.

```json
{
  "telemetry": [
    {"name": "descent_nominal", "packet_hex": "01072a008808f812f0d1e41c58f385cfe2042607ce480f03", "usb_frame_hex": "050101072a1a8808f812f0d1e41c58f385cfe2042607ce480f039fff1ddcd400", "expect": {"version": 1, "unit_id": 7, "seq": 42, "tow_ms": 318245000, "lat_e7": 484758000, "lon_e7": -813305000, "alt_m": 1250, "descent_cms": 1830, "fix_type": 3, "sats": 14, "battery_mv": 3912, "phase": 3, "rssi_dbm": -97, "snr_qdb": 29}},
    {"name": "seq_max", "packet_hex": "0107ffff5810f81254d2e41c78f685cfbd042107ce470f03", "usb_frame_hex": "1f010107ffff5810f81254d2e41c78f685cfbd042107ce470f039eff1aaf6a00", "expect": {"version": 1, "unit_id": 7, "seq": 65535, "tow_ms": 318247000, "lat_e7": 484758100, "lon_e7": -813304200, "alt_m": 1213, "descent_cms": 1825, "fix_type": 3, "sats": 14, "battery_mv": 3911, "phase": 3, "rssi_dbm": -98, "snr_qdb": 26}},
    {"name": "seq_wrapped", "packet_hex": "010700002818f812b8d2e41c98f985cf99041e07cd470f03", "usb_frame_hex": "04010107011a2818f812b8d2e41c98f985cf99041e07cd470f039efff680c300", "expect": {"version": 1, "unit_id": 7, "seq": 0, "tow_ms": 318249000, "lat_e7": 484758200, "lon_e7": -813303400, "alt_m": 1177, "descent_cms": 1822, "fix_type": 3, "sats": 13, "battery_mv": 3911, "phase": 3, "rssi_dbm": -98, "snr_qdb": -10}},
    {"name": "never_had_fix", "packet_hex": "01070300ffffffff00000000000000000000000002361000", "usb_frame_hex": "050101070305ffffffff01010101010101010101010402361006d7ff26f1b600", "expect": {"version": 1, "unit_id": 7, "seq": 3, "tow_ms": 4294967295, "lat_e7": 0, "lon_e7": 0, "alt_m": 0, "descent_cms": 0, "fix_type": 0, "sats": 2, "battery_mv": 4150, "phase": 0, "rssi_dbm": -41, "snr_qdb": 38}},
    {"name": "fix_lost_holds_last", "packet_hex": "01070002684ff41282b7e41ca7d685cf4a0b008000b40f01", "usb_frame_hex": "040101071002684ff41282b7e41ca7d685cf4a0b028009b40f01a8ff0c3aee00", "expect": {"version": 1, "unit_id": 7, "seq": 512, "tow_ms": 318001000, "lat_e7": 484751234, "lon_e7": -813312345, "alt_m": 2890, "descent_cms": -32768, "fix_type": 0, "sats": 0, "battery_mv": 4020, "phase": 1, "rssi_dbm": -88, "snr_qdb": 12}},
    {"name": "altitude_max", "packet_hex": "0107840320d2f512c4b7e41c00d885cfff7f0000c9a10f02", "usb_frame_hex": "0e010107840320d2f512c4b7e41c06d885cfff7f010ac9a10f0287ffc3ff8700", "expect": {"version": 1, "unit_id": 7, "seq": 900, "tow_ms": 318100000, "lat_e7": 484751300, "lon_e7": -813312000, "alt_m": 32767, "descent_cms": 0, "fix_type": 3, "sats": 9, "battery_mv": 4001, "phase": 2, "rssi_dbm": -121, "snr_qdb": -61}},
    {"name": "south_east_hemisphere", "packet_hex": "01ff0100010000000008d0eb48b5205afbffff7f84480d04", "usb_frame_hex": "050101ff0102010101011508d0eb48b5205afbffff7f84480d047effb04c3500", "expect": {"version": 1, "unit_id": 255, "seq": 1, "tow_ms": 1, "lat_e7": -338688000, "lon_e7": 1512093000, "alt_m": -5, "descent_cms": 32767, "fix_type": 2, "sats": 4, "battery_mv": 3400, "phase": 4, "rssi_dbm": -130, "snr_qdb": -80}},
    {"name": "corrupt_one_bit", "usb_frame_hex": "050101072a1a8808f812f0d1e41c58f385cfe2042207ce480f039fff1ddcd400", "expect_error": "crc"},
    {"name": "truncated", "usb_frame_hex": "050101072a1a8808f812f0d1e41c58f385cf00", "expect_error": "any"},
    {"name": "unknown_version", "usb_frame_hex": "050102072a1a8808f812f0d1e41c58f385cfe2042607ce480f039fff1d76eb00", "expect_error": "unsupported_version"}
  ],
  "control": [
    {"name": "cmd_set_freq_915MHz", "usb_frame_hex": "0810c0ca893651b000"},
    {"name": "cmd_get_status", "usb_frame_hex": "0411e0e300"},
    {"name": "status_ok_after_set", "usb_frame_hex": "03021007c0ca8936ae2e00"}
  ]
}
```

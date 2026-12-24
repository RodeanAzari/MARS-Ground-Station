# MARS Ground Station

[![CI](https://github.com/RodeanAzari/MARS-Ground-Station/actions/workflows/ci.yml/badge.svg)](https://github.com/RodeanAzari/MARS-Ground-Station/actions/workflows/ci.yml)

A terminal app that tracks a student rocket. MARS is a GPS tracker built by the
WE Rocketry avionics sub-team for Launch Canada. The tracker in the rocket sends
its position over 915 MHz LoRa every 2 seconds. A receiver on a tripod passes it
over USB to a laptop, and this app runs on that laptop.

![The dashboard during descent: altitude, position, radio signal and predicted landing area](docs/images/descent.png)

- **Records first.** Every byte is written to disk before anything decodes it,
  so a flight can always be replayed.
- **Go/no-go screen** for the pad. Missing data is never GO.
- **Alarms** for lost packets, lost GPS, low battery, a failed log or an
  unplugged cable.
- **Landing area** predicted during descent.
- **Live map** in Google Earth.
- **Report export** as CSV, JSON and plots.
- **Built-in flight simulator**, so you can try all this without a rocket.
- Needs no internet at the launch site.

| Go/no-go screen | Exported plot |
| --- | --- |
| ![Go/no-go checks, all GO](docs/images/go-no-go.png) | ![Altitude over time](docs/images/altitude.svg) |

All pictures show simulated flights.

**Not finished yet:** `mars live` has not been tried with real hardware, and the
receiver's frequency cannot be set from the app. The landing prediction has been
tested on simulated flights only ([results](docs/landing-estimator.md)).

**[Download the latest release](https://github.com/RodeanAzari/MARS-Ground-Station/releases/latest)**
for Windows, macOS or Linux. To try it from source instead, install Rust from https://rustup.rs and run
`cargo run --release -- simulate --speed 5` in the project folder.

## Install on Windows

You need `mars-<version>-windows-x64.zip` from the
[latest release](https://github.com/RodeanAzari/MARS-Ground-Station/releases/latest)
and nothing else.

1. Right-click the zip, choose **Extract All**, and open the extracted folder,
   the one that contains `mars.exe`.
2. Open a terminal in that folder: click the address bar of the Explorer window,
   type `powershell` and press Enter.
3. Type `.\mars --version` and press Enter. It should print the version.

Double-clicking `mars.exe` only flashes a window. It has to be started from a
terminal. If Windows says it protected your PC, choose **More info**, then **Run
anyway**: the program is not signed. Do that only with a copy from this page or
the team.

All commands below are for that terminal. Everything mars writes goes into the
same folder. macOS and Linux are described at the end.

## Try it without a rocket

```
.\mars simulate --speed 5
```

This plays an invented flight five times faster than real time. Watch the phase
go from PAD to LANDED, then press `q`. If the text does not fit, make the
window larger: it needs 80 columns and 24 rows.

| Key | What it does |
| --- | --- |
| `g` | Go/no-go checks, and back |
| `t` | Use the rocket's average position on the pad as the tripod position and ground level |
| `m` | Mute the alarm sound. Alarms stay visible |
| `q` | Quit. Asks first if packets are arriving |

- `--` means the tracker did not send this value.
- `OLD` means the value is no longer current. The last position stays on screen,
  because the recovery team needs it.
- `LANDING` is an area. The rocket should land inside the circle about 95 % of
  the time.

## Before launch day, with internet

1. Install Google Earth Pro and look at the launch site in it, zoomed in and
   out over the whole area where the rocket could land. Offline it shows only
   places it has already loaded.
2. Copy `mars.example.toml` to `mars.toml` and fill it in with Notepad:

   ```
   copy mars.example.toml mars.toml
   notepad mars.toml
   ```

   Most important are `unit_id` and the two `main_` values. Without the
   `main_` values the landing area is wrong until the main parachute is open.
3. Run `.\mars simulate --speed 5` once more. It reports mistakes in `mars.toml`.

## At the launch site

1. Plug in the receiver and find its port with `.\mars ports`. If you are not sure
   which one it is, unplug it and look which one disappears.
2. Start receiving, with your port instead of COM5:

   ```
   .\mars live --port COM5
   ```

   Add `--format text` for the Feather prototype.
3. Check that the top line says `LOG OK` and `CONNECTED`.
4. If the tripod position is not in `mars.toml`, press `t` while the rocket is on
   the pad and has a 3D fix.
5. Press `g`. Launch only if every line says GO. UNKNOWN is not GO.
6. For the map, open `map\open_me.kml` in Google Earth Pro. It updates itself.
   Don't open `live.kml`, which does not.

If the USB cable comes out, plug it back in. mars reconnects by itself and keeps
recording. Keep the laptop from going to sleep.

## After the flight

The recording is in `logs`, named after its start time in UTC. **Copy it
somewhere safe first.** Then, with your file name:

```
.\mars replay logs\2026-08-20_153000.marslog --speed 10
.\mars export logs\2026-08-20_153000.marslog --out report
```

`export` writes `packets.csv`, `summary.json` and plots as SVG files, which open
in a browser. Files from an earlier export in the same folder are replaced. Add
`--landing 48.4712,-81.3391`, with the place where the rocket was found, to see
how good the landing prediction was.

Simulated flights are recorded in `logs-simulation`, never in `logs`.

## If something goes wrong

| You see | Do this |
| --- | --- |
| No new port in `mars ports` | Try another USB cable. Some only charge |
| `NOT CONNECTED` | Check the port name. Close other programs that use the port, such as the Arduino serial monitor |
| Connected, but no packets | Check `--format`, the antenna and that the tracker is on. Receiver and tracker must use the same frequency |
| "other units" counts up, but no data | `unit_id` in `mars.toml` is not our tracker's |
| `LOG FAILED` | The disk is full or the folder is write-protected. mars keeps trying |
| `mistake in mars.toml` | The message names the line |

`.\mars help` lists all commands, `.\mars help live` the options of one.

## macOS and Linux

The automatic tests pass on both, but nobody has used the app there yet. Extract the `.tar.gz`, open a terminal in
the folder and type `./mars` instead of `.\mars`.

- macOS blocks programs that are not signed. Allow it once with
  `xattr -d com.apple.quarantine mars`.
- Linux: if the port cannot be opened, add yourself to the `dialout` group with
  `sudo usermod -aG dialout $USER`, then log out and in again.

## More

- [Handover guide](docs/handover.md): how the code is built. Read it before you
  change something.
- [Packet and frame format](docs/packet-format.md)
- [Landing estimator: method and results](docs/landing-estimator.md)

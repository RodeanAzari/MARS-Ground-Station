# Landing estimator: method and results

**All numbers here are simulation results.** They come from this project's own
simulator, not from a real flight, OpenRocket or RocketPy.

## Result

The Kalman filter does not beat the line fit, so the line fit is the default.
`[landing] method = "kalman"` or `"off"` in `mars.toml` changes that.

200 flights, seeds 1 to 200, which were not used for tuning. Repeat with
`mars bench-estimator --runs 200`.

Main parachute values set in `mars.toml`:

| Before landing | Method | Median error | 95th percentile | Median radius | Inside the 95 % area |
| --- | --- | --- | --- | --- | --- |
| 60 s | Line fit | 138 m | 387 m | 263 m | 93.5 % |
| 60 s | Kalman | 142 m | 397 m | 277 m | 93.5 % |
| 30 s | Line fit | 40 m | 120 m | 90 m | 95.5 % |
| 30 s | Kalman | 42 m | 121 m | 98 m | 98.0 % |
| 10 s | Line fit | 15 m | 37 m | 32 m | 96.0 % |
| 10 s | Kalman | 14 m | 38 m | 33 m | 98.0 % |

With 200 flights, a true 95 % would show up as 92 to 98 %.

Main parachute values **not** set (single-stage estimate):

| Before landing | Method | Median error | 95th percentile | Median radius | Inside the 95 % area |
| --- | --- | --- | --- | --- | --- |
| 60 s | Line fit | 151 m | 422 m | 94 m | **32.0 %** |
| 60 s | Kalman | 150 m | 415 m | 105 m | **34.5 %** |
| 30 s | Line fit | 41 m | 125 m | 83 m | 83.0 % |
| 30 s | Kalman | 42 m | 124 m | 91 m | 85.5 % |
| 10 s | Line fit | 15 m | 37 m | 32 m | 96.0 % |
| 10 s | Kalman | 14 m | 38 m | 33 m | 98.0 % |

**Set `main_deploy_agl_m` and `main_descent_rate_ms` before a flight.** Without
them the area is wrong until the main parachute is open, because the app cannot
know how long the rocket will hang under it. A larger circle would only hide
that, so the dashboard, the map and the export show a warning instead.

## The simulated flights

Each flight draws its own values:

| Value | Range |
| --- | --- |
| Wind 10 m above ground | 0 to 10 m/s, stronger higher up (power law, exponent 1/7) |
| Wind direction | turns by up to 30 degrees per km of height, either way |
| Gusts | standard deviation 0 to 1.5 m/s per axis, lasting about 20 s |
| GPS noise | 2 to 5 m horizontally, 1.5 times that vertically |
| Packet loss | 0 to 40 % |
| Drogue descent rate | 18 to 32 m/s at ground level, faster in thin air |
| Main parachute, as configured | opens at 200 to 450 m, 5 to 8 m/s |
| Main parachute, in the flight | up to 20 m and 15 % away from that |

## How the area is calculated

The model is the one in section 9 of the specification: constant horizontal
speed, and the drogue and main parachute stages added up. The radius combines the
uncertainty of position, speed, height, descent rates and changing wind.

One term was missing at first, and the area held only 68 % at 60 s. Wind is
weaker near the ground, so the rocket drifts less far than its speed suggests.
`WIND_WEAKENS` (5 % of the drift) and `WIND_WEAKENS_MAIN` (27 % of the drift under
a main parachute still to open) account for it. They widen the area; they do not
move its centre. Moving it would use the same wind law as the simulator, and the
results would look better than they are.

The settings were chosen on seeds 10000 to 10999 and checked on 20000 to 20999.

## Limits

- The figures are averages. In tuning runs (line fit, 60 s before landing) the
  area held 99 % in wind under 3.3 m/s but 90 to 92 % above 6.6 m/s.
- The settings fit this simulator's wind. Real wind can differ more.
- The ground is taken to be as high as the launch site.
- A main parachute that fails to open is noticed only at 80 % of its opening
  height.
- The prototype's text format sends no flight phase, so it gets no prediction.

## Checking a real flight

`mars export flight.marslog --out report --landing LAT,LON`, with the place where
the rocket was found, writes the prediction error to `summary.json`.

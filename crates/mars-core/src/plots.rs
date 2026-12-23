//! SVG plots for the report. Each has one series, so one colour and no
//! legend. The table with the same numbers is packets.csv.

use crate::export::{Report, Row};
use crate::geo::{Position, bearing_deg, distance_m};
use plotters::coord::Shift;
use plotters::prelude::*;
use std::fmt::Display;
use std::ops::Range;

const SIZE: (u32, u32) = (900, 480);
const TRACK_SIZE: (u32, u32) = (800, 800);
const MARGIN: u32 = 18;
const X_LABELS: u32 = 48;
const Y_LABELS: u32 = 72;

const SERIES: RGBColor = RGBColor(0x25, 0x7d, 0xe0);
const INK: RGBColor = RGBColor(0x19, 0x19, 0x19);
const SECONDARY_INK: RGBColor = RGBColor(0x66, 0x66, 0x66);
const GRID: RGBColor = RGBColor(0xe7, 0xe7, 0xe7);
const AXIS: RGBColor = RGBColor(0xc2, 0xc2, 0xc2);

/// A line is not drawn across a longer time without data.
const MAX_GAP_S: f64 = 10.0;

type Points = Vec<(f64, f64)>;
type Plot = Result<Option<String>, String>;

pub(crate) fn draw_all(report: &Report) -> Result<Vec<(&'static str, Option<String>)>, String> {
    let rows: Vec<&Row> = report.rows.iter().filter(|r| r.counts()).collect();
    let with_fix = |r: &Row| r.fix == "3d" || r.fix == "2d";
    Ok(vec![
        (
            "altitude.svg",
            over_time(
                &rows,
                "Altitude above mean sea level",
                "Altitude (m)",
                |r| r.current_alt_msl_m(),
            )?,
        ),
        (
            "descent_rate.svg",
            over_time(
                &rows,
                "Descent rate (positive is down)",
                "Rate (m/s)",
                |r| r.descent_ms.filter(|_| with_fix(r)),
            )?,
        ),
        (
            "battery.svg",
            over_time(&rows, "Battery voltage", "Voltage (V)", |r| r.battery_v)?,
        ),
        (
            "rssi_distance.svg",
            over_distance(
                &rows,
                "Signal strength against distance",
                "RSSI (dBm)",
                |r| r.rssi_dbm,
            )?,
        ),
        (
            "snr_distance.svg",
            over_distance(&rows, "Signal to noise against distance", "SNR (dB)", |r| {
                r.snr_db
            })?,
        ),
        ("ground_track.svg", ground_track(report, &rows)?),
    ])
}

fn over_time(
    rows: &[&Row],
    title: &str,
    y_label: &str,
    value: impl Fn(&Row) -> Option<f64>,
) -> Plot {
    // A line for each stretch without a gap.
    let mut lines: Vec<Points> = Vec::new();
    let mut last_s = None;
    for row in rows {
        let Some(y) = value(row) else {
            last_s = None;
            continue;
        };
        let x = row.received_s;
        match lines.last_mut() {
            Some(line) if last_s.is_some_and(|last| x - last <= MAX_GAP_S) => line.push((x, y)),
            _ => lines.push(vec![(x, y)]),
        }
        last_s = Some(x);
    }
    let all: Points = lines.concat();
    draw(
        SIZE,
        title,
        "Time since the start of the log (s)",
        y_label,
        &all,
        false,
        |chart| {
            for line in &lines {
                if let [point] = line[..] {
                    chart.draw_series([dot(point)]).map_err(text)?;
                }
                chart
                    .draw_series(LineSeries::new(
                        line.iter().copied(),
                        SERIES.stroke_width(2),
                    ))
                    .map_err(text)?;
            }
            Ok(())
        },
    )
}

/// Slant range, because that is what the radio signal travels.
fn over_distance(rows: &[&Row], title: &str, y_label: &str, value: impl Fn(&Row) -> f64) -> Plot {
    let points: Points = rows
        .iter()
        .filter_map(|r| Some((r.slant_range_m?, value(r))))
        .collect();
    let x_label = "Straight-line distance from the tripod (m)";
    draw(SIZE, title, x_label, y_label, &points, false, |chart| {
        // A white ring keeps overlapping points apart.
        let ring = |&p: &(f64, f64)| Circle::new(p, 5, WHITE.filled());
        for point in &points {
            chart
                .draw_series([ring(point), dot(*point)])
                .map_err(text)?;
        }
        Ok(())
    })
}

fn ground_track(report: &Report, rows: &[&Row]) -> Plot {
    let track: Vec<Position> = rows
        .iter()
        .filter(|r| r.fix == "3d" || r.fix == "2d")
        .filter_map(|r| {
            Some(Position {
                lat: r.lat?,
                lon: r.lon?,
            })
        })
        .collect();
    let tripod = report.summary.site.as_ref().map(|s| Position {
        lat: s.tripod_lat,
        lon: s.tripod_lon,
    });
    let (Some(&first), Some(&last)) = (track.first(), track.last()) else {
        return Ok(None);
    };
    let (origin, origin_name) = match tripod {
        Some(tripod) => (tripod, "tripod"),
        None => (first, "first position"),
    };
    let local = |p: Position| {
        let (distance, bearing) = (distance_m(origin, p), bearing_deg(origin, p).to_radians());
        (distance * bearing.sin(), distance * bearing.cos())
    };
    let line: Points = track.iter().map(|&p| local(p)).collect();
    let mut all = line.clone();
    all.push((0.0, 0.0));
    draw(
        TRACK_SIZE,
        "Ground track",
        &format!("East of the {origin_name} (m)"),
        &format!("North of the {origin_name} (m)"),
        &all,
        true,
        |chart| {
            chart
                .draw_series(LineSeries::new(
                    line.iter().copied(),
                    SERIES.stroke_width(2),
                ))
                .map_err(text)?;
            for (point, name) in [((0.0, 0.0), origin_name), (local(last), "last position")] {
                let label = Text::new(
                    name.to_owned(),
                    (8, -22),
                    ("sans-serif", 15).into_font().color(&INK),
                );
                let marker =
                    EmptyElement::at(point) + Circle::new((0, 0), 5, SERIES.filled()) + label;
                chart.draw_series([marker]).map_err(text)?;
            }
            Ok(())
        },
    )
}

fn dot(point: (f64, f64)) -> Circle<(f64, f64), i32> {
    Circle::new(point, 4, SERIES.filled())
}

fn text(error: impl Display) -> String {
    error.to_string()
}

type Chart<'a, 'b> = ChartContext<
    'a,
    SVGBackend<'b>,
    Cartesian2d<plotters::coord::types::RangedCoordf64, plotters::coord::types::RangedCoordf64>,
>;

/// Axes around `points`, then whatever `series` draws. `None` without points.
fn draw(
    size: (u32, u32),
    title: &str,
    x_label: &str,
    y_label: &str,
    points: &[(f64, f64)],
    same_scale: bool,
    series: impl FnOnce(&mut Chart) -> Result<(), String>,
) -> Plot {
    if points.is_empty() {
        return Ok(None);
    }
    let mut svg = String::new();
    {
        let root: DrawingArea<SVGBackend, Shift> =
            SVGBackend::with_string(&mut svg, size).into_drawing_area();
        root.fill(&WHITE).map_err(text)?;
        let area = root
            .titled(title, ("sans-serif", 22).into_font().color(&INK))
            .map_err(text)?;

        let mut x_range = around(points.iter().map(|p| p.0));
        let mut y_range = around(points.iter().map(|p| p.1));
        if same_scale {
            // One metre has to be equally long in both directions.
            let (width, height) = area.dim_in_pixel();
            let width = f64::from(width.saturating_sub(2 * MARGIN + Y_LABELS).max(1));
            let height = f64::from(height.saturating_sub(2 * MARGIN + X_LABELS).max(1));
            let scale = (length(&x_range) / width).max(length(&y_range) / height);
            x_range = widen(&x_range, scale * width);
            y_range = widen(&y_range, scale * height);
        }

        let mut chart = ChartBuilder::on(&area)
            .margin(MARGIN)
            .x_label_area_size(X_LABELS)
            .y_label_area_size(Y_LABELS)
            .build_cartesian_2d(x_range, y_range)
            .map_err(text)?;
        chart
            .configure_mesh()
            .x_desc(x_label)
            .y_desc(y_label)
            .x_label_formatter(&tick)
            .y_label_formatter(&tick)
            .light_line_style(TRANSPARENT)
            .bold_line_style(GRID)
            .axis_style(AXIS)
            .label_style(("sans-serif", 14).into_font().color(&SECONDARY_INK))
            .axis_desc_style(("sans-serif", 15).into_font().color(&SECONDARY_INK))
            .draw()
            .map_err(text)?;
        series(&mut chart)?;
        root.present().map_err(text)?;
    }
    Ok(Some(svg))
}

/// `500` rather than `500.0`, and no rounding errors such as `4.0600000001`.
fn tick(value: &f64) -> String {
    ((value * 1000.0).round() / 1000.0).to_string()
}

/// The range of the values with a little room on each side.
fn around(values: impl Iterator<Item = f64> + Clone) -> Range<f64> {
    let low = values.clone().fold(f64::INFINITY, f64::min);
    let high = values.fold(f64::NEG_INFINITY, f64::max);
    let room = if high > low { (high - low) * 0.05 } else { 1.0 };
    low - room..high + room
}

fn length(range: &Range<f64>) -> f64 {
    range.end - range.start
}

fn widen(range: &Range<f64>, wanted: f64) -> Range<f64> {
    let middle = (range.start + range.end) / 2.0;
    middle - wanted / 2.0..middle + wanted / 2.0
}

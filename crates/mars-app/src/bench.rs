//! Prints the comparison of the two landing estimators.

use anyhow::Result;
use mars_core::bench::compare;
use mars_core::estimator::Method;

/// The first seed. Tuning used seeds from 10000 up, so these are new to it.
const FIRST_SEED: u64 = 1;

pub fn run(runs: u64) -> Result<()> {
    println!("SIMULATION RESULTS, {runs} flights with random wind, GPS noise and packet loss");
    for (know_main, title) in [
        (true, "Main parachute values set in mars.toml"),
        (
            false,
            "Main parachute values not set (single-stage estimate)",
        ),
    ] {
        println!("\n{title}");
        println!(
            "method    before landing  flights  median error  95th pct error  median radius  inside the 95 % area"
        );
        for score in compare(FIRST_SEED, runs, know_main)? {
            let method = match score.method {
                Method::LineFit => "line fit",
                Method::Kalman => "Kalman",
            };
            println!(
                "{method:<9} {:>12} s  {:>7}  {:>10.0} m  {:>12.0} m  {:>11.0} m  {:>18.1} %",
                score.seconds_before,
                score.flights,
                score.median_error_m,
                score.p95_error_m,
                score.median_radius_m,
                score.inside_percent
            );
        }
    }
    Ok(())
}

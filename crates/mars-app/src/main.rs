mod replay;
mod report;
mod simulate;

use anyhow::Result;
use clap::{Parser, Subcommand};
use mars_core::sim::SimConfig;
use replay::Speed;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "mars", version, about = "MARS rocket tracker ground station")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Play back a recorded flight
    Replay {
        /// The .marslog file
        log: PathBuf,
        /// 1 is real time, 10 is ten times faster, "max" does not wait
        #[arg(long, default_value = "1")]
        speed: Speed,
    },
    /// Simulate a flight and record it like a real one
    Simulate {
        /// The same seed gives the same flight
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Fraction of packets lost, 0 to 1
        #[arg(long, default_value_t = 0.1)]
        loss: f64,
        /// GPS error in metres (standard deviation)
        #[arg(long, default_value_t = 3.0)]
        noise: f64,
        /// Wind speed near the ground in m/s
        #[arg(long, default_value_t = 6.0)]
        wind: f64,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Replay { log, speed } => replay::run(&log, speed),
        Command::Simulate {
            seed,
            loss,
            noise,
            wind,
        } => simulate::run(&SimConfig {
            seed,
            loss,
            noise_m: noise,
            wind_ms: wind,
        }),
    }
}

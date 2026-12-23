use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use mars_core::frame::FrameDecoder;
use mars_core::rawlog::{LogWriter, StreamFormat};
use mars_core::sim::{SimConfig, simulate};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Logs go in this folder, inside the folder the app is started from.
const LOG_FOLDER: &str = "logs";

#[derive(Parser)]
#[command(name = "mars", version, about = "MARS rocket tracker ground station")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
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
        Command::Simulate {
            seed,
            loss,
            noise,
            wind,
        } => run_simulation(&SimConfig {
            seed,
            loss,
            noise_m: noise,
            wind_ms: wind,
        }),
    }
}

fn run_simulation(config: &SimConfig) -> Result<()> {
    let flight = simulate(config)?;

    let folder = Path::new(LOG_FOLDER);
    std::fs::create_dir_all(folder).context("cannot create the log folder")?;
    let start = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("the system clock is set before 1970")?;
    let start_unix_ms = i64::try_from(start.as_millis())?;
    let (mut log, path) = LogWriter::create(folder, start_unix_ms, StreamFormat::Binary)
        .context("cannot create the log file")?;

    let mut decoder = FrameDecoder::new();
    for chunk in &flight.chunks {
        // Always log before decoding.
        log.write(chunk.ms_since_start, &chunk.bytes)
            .context("cannot write the log")?;
        for error in decoder
            .push(&chunk.bytes)
            .into_iter()
            .filter_map(Result::err)
        {
            eprintln!("decode error: {error}");
        }
    }

    println!("SIMULATED flight, seed {}", config.seed);
    println!("log              {}", path.display());
    println!("packets sent     {}", flight.sent);
    println!("packets decoded  {}", decoder.counts().ok);
    println!("decode errors    {}", decoder.counts().errors());
    Ok(())
}

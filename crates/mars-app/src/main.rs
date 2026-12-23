mod config;
mod dashboard;
mod export;
mod map;
mod plain;
mod report;
mod source;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use config::Config;
use dashboard::App;
use map::LiveMap;
use mars_core::rawlog::{Log, LogHeader, StreamFormat};
use mars_core::session::Session;
use mars_core::sim::{self, SimConfig, simulate};
use mars_core::state::StateConfig;
use source::{Clock, Recorder, Source, Speed};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "mars", version, about = "MARS rocket tracker ground station")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List the serial ports
    Ports,
    /// Receive from the tripod receiver
    Live {
        /// For example COM5. See `mars ports`
        #[arg(long)]
        port: String,
        /// "text" is for the Feather prototype
        #[arg(long, value_enum, default_value_t = Format::Binary)]
        format: Format,
    },
    /// Play back a recorded flight
    Replay {
        /// The .marslog file
        log: PathBuf,
        /// 1 is real time, 10 is ten times faster, "max" prints everything at once
        #[arg(long, default_value = "1")]
        speed: Speed,
    },
    /// Write a table, a summary and plots of a recorded flight
    Export {
        /// The .marslog file
        log: PathBuf,
        /// Folder for the results. Files from an earlier export are replaced
        #[arg(long)]
        out: PathBuf,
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
        /// 1 is real time, 10 is ten times faster, "max" prints everything at once
        #[arg(long, default_value = "1")]
        speed: Speed,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Binary,
    Text,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Ports => list_ports(),
        Command::Live { port, format } => {
            let config = Config::load()?;
            let format = match format {
                Format::Binary => StreamFormat::Binary,
                Format::Text => StreamFormat::Text,
            };
            let clock = Clock::start(Speed::Times(1.0));
            let source = Source::live(port.clone(), Recorder::new("logs", format)?, clock);
            let session = Session::new(format, config.state()?);
            show(source, session, &config, format!("LIVE {port}"), "map")
        }
        Command::Replay { log: path, speed } => {
            let config = Config::load()?;
            let (log, header) = open_log(&path)?;
            // The log says how to read it, not the user or the config.
            let session = Session::new(header.format, config.state()?);
            let reads = log
                .records
                .into_iter()
                .map(|r| (r.ms_since_start, r.bytes))
                .collect();
            let source = Source::play(reads, None, Clock::start(speed));
            let title = "REPLAY, NOT LIVE".to_owned();
            show(source, session, &config, title, "map-replay")
        }
        Command::Export { log, out } => export::run(&log, &out, Config::load()?.state()?),
        Command::Simulate {
            seed,
            loss,
            noise,
            wind,
            speed,
        } => {
            let config = Config::load()?;
            let flight = simulate(&SimConfig {
                seed,
                loss,
                noise_m: noise,
                wind_ms: wind,
            })?;
            let reads = flight
                .chunks
                .into_iter()
                .map(|c| (c.ms_since_start, c.bytes))
                .collect();
            // The simulated rocket is not ours and flies somewhere else, so
            // the unit ID and site from the config would only get in the way.
            let state = StateConfig {
                unit_id: Some(sim::UNIT_ID),
                ..StateConfig::default()
            };
            let session = Session::new(StreamFormat::Binary, state);
            // Kept apart, so that a simulation can't end up in a report as a
            // real flight.
            let recorder = Recorder::new("logs-simulation", StreamFormat::Binary)?;
            let source = Source::play(reads, Some(recorder), Clock::start(speed));
            let title = "SIMULATION, NOT LIVE".to_owned();
            show(source, session, &config, title, "map-simulation")
        }
    }
}

/// The dashboard, or plain lines if there is no terminal to draw on or
/// everything comes at once.
///
/// Replays and simulations have their own map folder, so that they can't
/// overwrite the map of a live flight.
fn show(
    source: Source,
    session: Session,
    config: &Config,
    title: String,
    map_folder: &str,
) -> Result<()> {
    let map = LiveMap::new(map_folder.into(), title.clone());
    if source.clock.speed == Speed::Max || !std::io::stdout().is_terminal() {
        plain::run(source, session, map, &title);
        Ok(())
    } else {
        let app = App::new(session, config.limits(), config.alarm_limits(), title);
        dashboard::run(source, app, map)
    }
}

fn open_log(path: &Path) -> Result<(Log, LogHeader)> {
    let log = Log::open(path).with_context(|| format!("cannot read {}", path.display()))?;
    let Some(header) = log.header else {
        bail!(
            "{} was cut off before any data was recorded",
            path.display()
        );
    };
    if let Some(offset) = log.damaged_at {
        eprintln!(
            "WARNING: the log is damaged or cut off at byte {offset}; using what comes before"
        );
    }
    Ok((log, header))
}

fn list_ports() -> Result<()> {
    use serialport::SerialPortType::{BluetoothPort, PciPort, Unknown, UsbPort};
    let ports = serialport::available_ports().context("cannot list the serial ports")?;
    if ports.is_empty() {
        println!("no serial ports found");
    }
    for port in ports {
        let kind = match port.port_type {
            UsbPort(usb) => format!("USB {}", usb.product.unwrap_or_else(|| "device".to_owned())),
            BluetoothPort => "Bluetooth".to_owned(),
            PciPort => "built in, not a USB device".to_owned(),
            Unknown => "not identified as USB".to_owned(),
        };
        println!("{:<16} {kind}", port.port_name);
    }
    Ok(())
}

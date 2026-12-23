use crate::report;
use anyhow::{Context, Result};
use mars_core::rawlog::{LogWriter, StreamFormat};
use mars_core::session::Session;
use mars_core::sim::{SimConfig, simulate};
use mars_core::state::StateConfig;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Logs go in this folder, inside the folder the app is started from.
const LOG_FOLDER: &str = "logs";

pub fn run(config: &SimConfig) -> Result<()> {
    let flight = simulate(config)?;

    let folder = Path::new(LOG_FOLDER);
    std::fs::create_dir_all(folder).context("cannot create the log folder")?;
    let start = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("the system clock is set before 1970")?;
    let start_unix_ms = i64::try_from(start.as_millis())?;
    let (mut log, path) = LogWriter::create(folder, start_unix_ms, StreamFormat::Binary)
        .context("cannot create the log file")?;

    println!("SIMULATED flight, seed {}", config.seed);
    let mut session = Session::new(StreamFormat::Binary, StateConfig::default());
    let mut now_ms = 0;
    for chunk in &flight.chunks {
        now_ms = chunk.ms_since_start;
        // Always log before decoding.
        log.write(now_ms, &chunk.bytes)
            .context("cannot write the log")?;
        for event in session.receive(now_ms, &chunk.bytes) {
            report::problem(now_ms, &event);
        }
    }

    println!("log                {}", path.display());
    println!("packets sent       {}", flight.sent);
    report::summary(&session, now_ms);
    Ok(())
}

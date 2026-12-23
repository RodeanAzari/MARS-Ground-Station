use anyhow::{Context, Result};
use mars_core::export::{TrueLanding, analyse};
use mars_core::state::StateConfig;
use std::fs;
use std::path::Path;

pub fn run(
    log: &Path,
    out: &Path,
    config: StateConfig,
    landing: Option<TrueLanding>,
) -> Result<()> {
    let (log, header) = crate::open_log(log)?;
    let report = analyse(&log, header, config, landing);
    fs::create_dir_all(out).with_context(|| format!("cannot create {}", out.display()))?;
    let save = |name: &str, data: &[u8]| {
        let path = out.join(name);
        fs::write(&path, data).with_context(|| format!("cannot write {}", path.display()))?;
        println!("wrote {}", path.display());
        Ok::<(), anyhow::Error>(())
    };

    save("packets.csv", &report.csv()?)?;
    save("summary.json", report.json()?.as_bytes())?;
    for (name, plot) in report.plots()? {
        match plot {
            Some(svg) => save(name, svg.as_bytes())?,
            None => {
                // Don't leave one from an earlier export of another log.
                let _ = fs::remove_file(out.join(name));
                println!("no data for {name}");
            }
        }
    }

    let summary = &report.summary;
    println!(
        "{} packets received, {} lost",
        summary.packets_received, summary.packets_lost
    );
    if summary.packets_received == 0 && summary.packets_from_other_units > 0 {
        println!(
            "WARNING: only other units were heard. Is unit_id in mars.toml right for this log?"
        );
    }
    match &summary.site {
        None => {
            println!("WARNING: no tripod position, so there are no distances. Set it in mars.toml")
        }
        Some(site) => println!("distances are from the tripod ({})", site.source),
    }
    if let Some(landing) = &summary.landing {
        if landing.predictions.is_empty() {
            println!("WARNING: no landing prediction was possible in this flight");
        }
        for p in &landing.predictions {
            let when = p.seconds_before_landing.map_or_else(
                || "last landing prediction".to_owned(),
                |s| format!("predicted {s} s before landing"),
            );
            println!(
                "{when}: {:.0} m off, {} the 95 % area of {:.0} m",
                p.error_m,
                if p.inside_area { "inside" } else { "OUTSIDE" },
                p.radius_m
            );
        }
        if landing.single_stage {
            println!("{}", crate::report::SINGLE_STAGE);
        }
    }
    Ok(())
}

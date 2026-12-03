use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Parser;
use tracing::{error, info, warn};

mod assets;
mod changes;
mod config;
mod dns;
mod lsa;
mod merge;
mod model;
mod render;
mod source;

use config::Config;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Path to config file
    #[arg(long, env = "ROUTER_MAP_CONFIG", default_value = "config.toml")]
    config: PathBuf,

    /// Map output directory
    #[arg(long, env = "ROUTER_MAP_OUTPUT")]
    output: Option<PathBuf>,

    /// Changes output directory
    #[arg(long, env = "ROUTER_MAP_CHANGES_OUTPUT")]
    changes_output: Option<PathBuf>,

    /// Disable change history for this run
    #[arg(long)]
    no_changes: bool,

    /// Regenerate every N seconds; optional value overrides config
    #[arg(long, num_args = 0..=1, default_missing_value = "0")]
    watch: Option<u64>,
}

#[tokio::main]
async fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .compact()
        .init();

    let code = match run(Cli::parse()).await {
        Ok(code) => code,
        Err(e) => {
            error!("{e:#}");
            exit_code(&e)
        }
    };
    std::process::exit(code);
}

async fn run(cli: Cli) -> Result<i32> {
    let mut cfg = Config::load(&cli.config)?;
    if let Some(output) = cli.output {
        cfg.global.output = output;
    }
    if let Some(output) = cli.changes_output {
        cfg.global.changes_output = Some(output);
    }
    if cli.no_changes {
        cfg.global.changes = false;
    }
    let interval = cli.watch.map(|s| if s == 0 { cfg.global.watch } else { s });

    if let Some(interval) = interval {
        let interval = interval.max(1);
        info!("watching every {interval}s");
        loop {
            match run_once(&cfg).await {
                Ok(true) => {}
                Ok(false) => warn!("all routers failed; keeping previous output"),
                Err(e) => warn!("run failed: {e:#}"),
            }
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(interval)) => {}
            }
        }
        Ok(0)
    } else if run_once(&cfg).await? {
        Ok(0)
    } else {
        bail!("all routers failed")
    }
}

/// Returns Ok(false) when every router failed.
async fn run_once(cfg: &Config) -> Result<bool> {
    let polled = source::poll_all(cfg).await;
    let failed: Vec<String> = polled
        .iter()
        .filter(|r| r.error.is_some())
        .map(|r| r.name.clone())
        .collect();
    if !polled.is_empty() && failed.len() == polled.len() {
        for r in &polled {
            if let Some(e) = &r.error {
                error!("{}: {e}", r.name);
            }
        }
        return Ok(false);
    }

    let (mut graph, mut warnings) = merge::build(cfg, polled, vec![]).await?;
    assets::copy_all(cfg, &mut graph, &mut warnings)?;
    graph.warnings.extend(warnings);
    render::redact(&mut graph, cfg);

    let changes_enabled = cfg.global.changes;
    let changes_dir = cfg.changes_dir();
    let output_dir = cfg.output_dir();

    if changes_enabled {
        let previous = render::read_graph(&output_dir.join("data.json"))?;
        let mut history = render::read_history(&changes_dir.join("changes.json"))?;
        let run = changes::diff(cfg, previous.as_ref(), &graph, &graph.warnings, failed);
        changes::append(&mut history, run, cfg.global.history_runs);
        render::write_history(&changes_dir, &mut history, cfg)?;
    }

    render::write_site(cfg, &graph, changes_enabled)?;
    info!(
        "wrote {} nodes and {} links to {}",
        graph.nodes.len(),
        graph.links.len(),
        output_dir.display()
    );
    Ok(true)
}

fn exit_code(e: &anyhow::Error) -> i32 {
    let msg = format!("{e:#}");
    if msg.contains("all routers failed") {
        3
    } else if msg.contains("writing") {
        2
    } else {
        1
    }
}

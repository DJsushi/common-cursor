//! `common-cursor-server --config <file.toml>`: see the `cc_server` crate docs.
#![allow(clippy::print_stdout)] // prints its ticket

use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use tracing::info;

/// Standalone common-cursor coordinator: hosts many sessions.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// TOML configuration file.
    #[arg(long)]
    config: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
    let text = std::fs::read_to_string(&args.config)
        .with_context(|| format!("reading {}", args.config.display()))?;
    let config = cc_server::Config::from_toml(&text)
        .with_context(|| format!("parsing {}", args.config.display()))?;
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let server = cc_server::start(&config).await?;
            let ticket = server.ticket();
            info!(%ticket, "create sessions with `common-cursor create <ticket> <name>`");
            println!("{ticket}");
            wait_for_signal().await?;
            server.shutdown().await;
            Ok(())
        })
}

/// Wait for SIGINT or SIGTERM.
async fn wait_for_signal() -> anyhow::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    tokio::select! {
        _ = term.recv() => info!("SIGTERM"),
        _ = int.recv() => info!("SIGINT"),
    }
    Ok(())
}

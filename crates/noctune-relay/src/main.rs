use anyhow::{Context, Result, bail};
use noctune_relay::config::{RelayConfig, RelayMode};
use noctune_relay::spawn_relay;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,noctune_relay=debug")),
        )
        .init();

    let args = parse_cli_args()?;
    let mut cfg = RelayConfig::load(args.config_path.as_deref())?;

    if let Some(listen) = args.listen_addr {
        cfg.listen_addr = listen;
    }
    if let Some(public_url) = args.public_url {
        cfg.public_url = public_url;
    }
    if let Some(mode) = args.mode {
        cfg.mode = mode;
    }
    cfg.validate()?;

    let handle = spawn_relay(cfg).await?;
    wait_for_shutdown_signal().await;
    tracing::info!("shutdown signal received; stopping noctune-relay");
    handle.shutdown().await;
    Ok(())
}

struct CliArgs {
    config_path: Option<PathBuf>,
    listen_addr: Option<String>,
    public_url: Option<String>,
    mode: Option<RelayMode>,
}

fn parse_cli_args() -> Result<CliArgs> {
    let mut out = CliArgs {
        config_path: None,
        listen_addr: None,
        public_url: None,
        mode: None,
    };

    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--config" | "-c" => {
                let val = iter
                    .next()
                    .context("missing value after --config")?;
                out.config_path = Some(PathBuf::from(val));
            }
            "--listen" | "-l" => {
                let val = iter
                    .next()
                    .context("missing value after --listen")?;
                out.listen_addr = Some(val);
            }
            "--public-url" => {
                let val = iter
                    .next()
                    .context("missing value after --public-url")?;
                out.public_url = Some(val);
            }
            "--mode" => {
                let val = iter
                    .next()
                    .context("missing value after --mode")?;
                out.mode = Some(val.parse()?);
            }
            "--help" | "-h" => {
                println!(
                    "noctune-relay [--config <path>] [--listen <addr>] [--public-url <url>] [--mode official|private|community]"
                );
                std::process::exit(0);
            }
            other => {
                bail!("unknown argument '{other}' (use --help for usage)");
            }
        }
    }
    Ok(out)
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let ctrl_c = tokio::signal::ctrl_c();
        match sigterm {
            Some(ref mut term) => {
                tokio::select! {
                    _ = ctrl_c => {}
                    _ = term.recv() => {}
                }
            }
            None => {
                let _ = ctrl_c.await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

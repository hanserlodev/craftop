mod backend;
mod collectors;
mod config;
mod rcon;
mod ui;

use anyhow::{Result, bail};
use backend::ServerBackend;
use backend::remote::RemoteBackend;
use clap::Parser;
use config::{BackendKind, CliArgs};
use rcon::RconClient;
use std::sync::Arc;
use tokio::sync::Mutex;

#[tokio::main]
async fn main() -> Result<()> {
    let args = CliArgs::parse();
    let cfg = config::load(&args)?;

    let rcon = Arc::new(Mutex::new(RconClient::new(
        cfg.rcon.host.clone(),
        cfg.rcon.port,
        cfg.rcon.password.clone(),
    )));

    let backend: Arc<dyn ServerBackend> = match cfg.general.backend {
        BackendKind::Remote | BackendKind::Auto => Arc::new(RemoteBackend::new(
            &cfg.rcon.host,
            cfg.rcon.port,
            Arc::clone(&rcon),
        )),
        BackendKind::Docker => {
            bail!("Docker backend is scheduled for Phase 2 — use `--backend remote` for now")
        }
        BackendKind::Systemd => {
            bail!("systemd backend is scheduled for Phase 2 — use `--backend remote` for now")
        }
    };

    // Restore terminal cleanly if a panic occurs while in raw mode
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crossterm::terminal::disable_raw_mode();
        let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen);
        default_hook(info);
    }));

    let handle = collectors::spawn_collector(cfg, backend, rcon);
    ui::run(handle)
}

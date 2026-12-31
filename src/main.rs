mod backend;
mod collectors;
mod config;
mod rcon;
mod ui;

use anyhow::Result;
use clap::Parser;
use config::CliArgs;
use rcon::RconClient;
use std::sync::Arc;
use tokio::sync::Mutex;

#[tokio::main]
async fn main() -> Result<()> {
    let args = CliArgs::parse();

    if args.list {
        let instances = backend::discover::discover_all().await;
        backend::discover::print_instances(&instances);
        return Ok(());
    }

    let cfg = config::load(&args)?;

    let rcon = Arc::new(Mutex::new(RconClient::new(
        cfg.rcon.host.clone(),
        cfg.rcon.port,
        cfg.rcon.password.clone(),
    )));

    let backend = backend::resolve_backend(&cfg, &args, Arc::clone(&rcon)).await?;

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

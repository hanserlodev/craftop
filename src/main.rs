mod backend;
mod collectors;
mod config;
mod rcon;
mod ui;

use anyhow::Result;
use clap::Parser;
use config::CliArgs;

#[tokio::main]
async fn main() -> Result<()> {
    let args = CliArgs::parse();

    if args.list {
        let instances = backend::discover::discover_all().await;
        backend::discover::print_instances(&instances);
        return Ok(());
    }

    let mut cfg = config::load(&args)?;
    let (backend, rcon) = backend::resolve_backend(&mut cfg, &args).await?;

    // Restore terminal cleanly if a panic occurs while in raw mode
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crossterm::terminal::disable_raw_mode();
        let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen);
        default_hook(info);
    }));

    let handle = collectors::spawn_collector(cfg, backend, rcon);
    tokio::task::spawn_blocking(move || ui::run(handle)).await??;
    Ok(())
}

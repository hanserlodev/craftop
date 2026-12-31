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
    let cfg = config::load(&args)?;

    println!(
        "craftop v{} — backend: {:?} (plan listo en PLAN.md)",
        env!("CARGO_PKG_VERSION"),
        cfg.general.backend
    );

    Ok(())
}

use anyhow::Result;
use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    #[default]
    Auto,
    Docker,
    Systemd,
    Remote,
}

#[derive(Debug, Parser)]
#[command(
    name = "craftop",
    version,
    about = "btop-style TUI for Minecraft servers"
)]
pub struct CliArgs {
    /// Path to config file (defaults to ~/.config/craftop/config.toml)
    #[arg(short, long)]
    pub config: Option<PathBuf>,

    /// Backend to use
    #[arg(short, long, value_enum)]
    pub backend: Option<BackendKind>,

    /// Docker container name (for docker backend)
    #[arg(long)]
    pub container: Option<String>,

    /// systemd unit name (for systemd backend)
    #[arg(long)]
    pub unit: Option<String>,

    /// RCON host (e.g. 127.0.0.1)
    #[arg(long, env = "CRAFTOP_RCON_HOST")]
    pub rcon_host: Option<String>,

    /// RCON port
    #[arg(long, env = "CRAFTOP_RCON_PORT")]
    pub rcon_port: Option<u16>,

    /// RCON password
    #[arg(long, env = "CRAFTOP_RCON_PASSWORD")]
    pub rcon_password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub general: GeneralConfig,
    #[serde(default)]
    pub rcon: RconConfig,
    #[serde(default)]
    pub docker: DockerConfig,
    #[serde(default)]
    pub systemd: SystemdConfig,
    #[serde(default)]
    pub homelab: HomelabConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralConfig {
    pub name: String,
    pub refresh_ms: u64,
    pub backend: BackendKind,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            name: "Minecraft Server".to_string(),
            refresh_ms: 2000,
            backend: BackendKind::Auto,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RconConfig {
    pub host: String,
    pub port: u16,
    pub password: String,
}

impl Default for RconConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 25575,
            password: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DockerConfig {
    pub container: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SystemdConfig {
    pub unit: Option<String>,
    pub user: bool,
    pub server_dir: Option<PathBuf>,
    pub backup_cmd: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomelabConfig {
    pub lazymc_unit: Option<String>,
    pub playit_unit: Option<String>,
    pub tailscale_unit: Option<String>,
    pub hwmon_sensors: bool,
}

impl Default for HomelabConfig {
    fn default() -> Self {
        Self {
            lazymc_unit: None,
            playit_unit: None,
            tailscale_unit: None,
            hwmon_sensors: true,
        }
    }
}

pub fn load(args: &CliArgs) -> Result<AppConfig> {
    let mut cfg = if let Some(path) = &args.config {
        let raw = std::fs::read_to_string(path)?;
        toml::from_str(&raw)?
    } else if let Some(dirs) = directories::ProjectDirs::from("", "", "craftop") {
        let default_path = dirs.config_dir().join("config.toml");
        if default_path.exists() {
            let raw = std::fs::read_to_string(default_path)?;
            toml::from_str(&raw)?
        } else {
            AppConfig::default()
        }
    } else {
        AppConfig::default()
    };

    if let Some(b) = args.backend {
        cfg.general.backend = b;
    }
    if let Some(c) = &args.container {
        cfg.docker.container = Some(c.clone());
    }
    if let Some(u) = &args.unit {
        cfg.systemd.unit = Some(u.clone());
    }
    if let Some(h) = &args.rcon_host {
        cfg.rcon.host = h.clone();
    }
    if let Some(p) = args.rcon_port {
        cfg.rcon.port = p;
    }
    if let Some(pw) = &args.rcon_password {
        cfg.rcon.password = pw.clone();
    }

    Ok(cfg)
}

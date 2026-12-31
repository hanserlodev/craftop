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
    Local,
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

    /// List all detected Minecraft instances (Docker, systemd, local JVM) and exit
    #[arg(short = 'l', long)]
    pub list: bool,

    /// Interactively pick which detected Minecraft instance to monitor
    #[arg(short = 'p', long)]
    pub pick: bool,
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
    #[serde(default = "default_mc_port")]
    pub mc_port: u16,
}

fn default_mc_port() -> u16 {
    25565
}

impl Default for HomelabConfig {
    fn default() -> Self {
        Self {
            lazymc_unit: None,
            playit_unit: None,
            tailscale_unit: None,
            hwmon_sensors: true,
            mc_port: default_mc_port(),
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

    hydrate_rcon_from_properties(&mut cfg, args.rcon_port.is_some());

    Ok(cfg)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerProperties {
    pub rcon_port: Option<u16>,
    pub rcon_password: Option<String>,
    pub enable_rcon: Option<bool>,
    pub server_port: Option<u16>,
    pub motd: Option<String>,
}

/// Parse Java `.properties` format used by Minecraft's `server.properties`.
pub fn parse_server_properties(raw: &str) -> ServerProperties {
    let mut props = ServerProperties::default();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            continue;
        }
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "rcon.port" => {
                props.rcon_port = val.parse::<u16>().ok();
            }
            "rcon.password" if !val.is_empty() => {
                props.rcon_password = Some(val.to_string());
            }
            "enable-rcon" => {
                props.enable_rcon = val.parse::<bool>().ok();
            }
            "server-port" => {
                props.server_port = val.parse::<u16>().ok();
            }
            "motd" if !val.is_empty() => {
                props.motd = Some(val.to_string());
            }
            _ => {}
        }
    }
    props
}

/// Hydrate `server_dir`, RCON credentials, and `homelab.mc_port` from a discovered server directory.
pub fn hydrate_from_server_dir(cfg: &mut AppConfig, dir: &std::path::Path, cli_port_set: bool) {
    if cfg.systemd.server_dir.is_none() {
        cfg.systemd.server_dir = Some(dir.to_path_buf());
    }

    let props_path = dir.join("server.properties");
    if let Ok(raw) = std::fs::read_to_string(&props_path) {
        let props = parse_server_properties(&raw);
        if cfg.rcon.password.is_empty()
            && let Some(pw) = props.rcon_password
        {
            cfg.rcon.password = pw;
        }
        if !cli_port_set
            && cfg.rcon.port == 25575
            && let Some(port) = props.rcon_port
        {
            cfg.rcon.port = port;
        }
        if cfg.homelab.mc_port == 25565
            && let Some(port) = props.server_port
        {
            cfg.homelab.mc_port = port;
        }
    }
}

/// If RCON password is still empty, attempt to read `server.properties` from `systemd.server_dir`
/// or the current working directory.
pub fn hydrate_rcon_from_properties(cfg: &mut AppConfig, cli_port_set: bool) {
    let mut candidates = Vec::new();
    if let Some(dir) = &cfg.systemd.server_dir {
        candidates.push(dir.clone());
    }
    candidates.push(PathBuf::from("."));

    for dir in candidates {
        if dir.join("server.properties").exists() {
            hydrate_from_server_dir(cfg, &dir, cli_port_set);
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_server_properties_rcon_fields() {
        let raw = r#"
#Minecraft server properties
enable-rcon=true
rcon.port=25580
rcon.password=super_secret_123
server-port=25566
motd=My Homelab SMP
"#;
        let props = parse_server_properties(raw);
        assert_eq!(props.enable_rcon, Some(true));
        assert_eq!(props.rcon_port, Some(25580));
        assert_eq!(props.rcon_password.as_deref(), Some("super_secret_123"));
        assert_eq!(props.server_port, Some(25566));
        assert_eq!(props.motd.as_deref(), Some("My Homelab SMP"));
    }

    #[test]
    fn ignores_empty_rcon_password() {
        let raw = "enable-rcon=false\nrcon.password=\nrcon.port=25575\n";
        let props = parse_server_properties(raw);
        assert_eq!(props.enable_rcon, Some(false));
        assert_eq!(props.rcon_password, None);
        assert_eq!(props.rcon_port, Some(25575));
    }
}

//! Server backends: Docker (`itzg/minecraft-server`), systemd, and remote RCON.

pub mod discover;
pub mod docker;
pub mod local;
pub mod remote;
pub mod systemd;

use crate::backend::discover::{InstanceSource, discover_all, pick_instance_interactive};
use crate::backend::docker::DockerBackend;
use crate::backend::local::LocalProcessBackend;
use crate::backend::remote::RemoteBackend;
use crate::backend::systemd::SystemdBackend;
use crate::config::{AppConfig, BackendKind, CliArgs};
use crate::rcon::RconClient;
use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ServiceStatus {
    Online {
        uptime: Option<String>,
    },
    Sleeping,
    #[default]
    Offline,
    Unknown(String),
}

impl ServiceStatus {
    pub fn label(&self) -> &str {
        match self {
            Self::Online { .. } => "ONLINE",
            Self::Sleeping => "SLEEPING",
            Self::Offline => "OFFLINE",
            Self::Unknown(_) => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProcessMetrics {
    pub cpu_percent: Option<f32>,
    pub rss_bytes: Option<u64>,
    pub heap_used_bytes: Option<u64>,
    pub heap_max_bytes: Option<u64>,
    pub net_rx_bytes: Option<u64>,
    pub net_tx_bytes: Option<u64>,
    pub pid: Option<u32>,
}

#[async_trait]
pub trait ServerBackend: Send + Sync {
    #[allow(dead_code)]
    fn kind(&self) -> BackendKind;
    fn label(&self) -> String;
    async fn status(&self) -> Result<ServiceStatus>;
    async fn metrics(&self) -> Result<ProcessMetrics>;
    async fn tail_logs(&self, lines: usize) -> Result<Vec<String>>;
    async fn start(&self) -> Result<()>;
    async fn stop(&self) -> Result<()>;
    async fn restart(&self) -> Result<()>;
    async fn run_backup(&self) -> Result<String>;
}

enum SelectedBackend {
    Docker(String),
    Systemd {
        unit: String,
        user: bool,
    },
    Local {
        pid: u32,
        cwd: Option<std::path::PathBuf>,
    },
    Remote,
}

/// Resolve the active backend according to CLI flags, config file, and auto-detection,
/// hydrating `server_dir`, RCON credentials, and `mc_port` from the discovered instance
/// before constructing `RconClient`.
pub async fn resolve_backend(
    cfg: &mut AppConfig,
    args: &CliArgs,
) -> Result<(Arc<dyn ServerBackend>, Arc<Mutex<RconClient>>)> {
    let cli_port_set = args.rcon_port.is_some();

    let selected = match cfg.general.backend {
        BackendKind::Docker => {
            let container = match &cfg.docker.container {
                Some(name) => name.clone(),
                None => DockerBackend::detect_minecraft_container()
                    .await
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "no Docker container specified (use `--container <name>` or set `[docker].container`)"
                        )
                    })?,
            };
            SelectedBackend::Docker(container)
        }
        BackendKind::Systemd => {
            let (unit, user) = match &cfg.systemd.unit {
                Some(u) => {
                    let resolved_user = SystemdBackend::resolve_unit_scope(u, cfg.systemd.user).await;
                    cfg.systemd.user = resolved_user;
                    (u.clone(), resolved_user)
                }
                None => SystemdBackend::detect_minecraft_unit()
                    .await
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "no systemd unit specified (use `--unit <name>` or set `[systemd].unit`)"
                        )
                    })?,
            };
            SelectedBackend::Systemd { unit, user }
        }
        BackendKind::Local => {
            let instances = discover_all().await;
            let local = instances.into_iter().find_map(|i| match i.source {
                InstanceSource::LocalProcess { pid, cwd } => Some((pid, cwd)),
                _ => None,
            });
            let (pid, cwd) = local.ok_or_else(|| {
                anyhow::anyhow!("no running local Java Minecraft process detected")
            })?;
            SelectedBackend::Local { pid, cwd }
        }
        BackendKind::Remote => SelectedBackend::Remote,
        BackendKind::Auto => {
            if !args.pick {
                if let Some(container) = &cfg.docker.container {
                    SelectedBackend::Docker(container.clone())
                } else if let Some(unit) = &cfg.systemd.unit {
                    SelectedBackend::Systemd {
                        unit: unit.clone(),
                        user: cfg.systemd.user,
                    }
                } else if args.rcon_host.is_some() || args.rcon_password.is_some() {
                    SelectedBackend::Remote
                } else {
                    pick_from_discovery(false).await?
                }
            } else {
                pick_from_discovery(true).await?
            }
        }
    };

    // Hydrate `server_dir`, RCON password/port, and `mc_port` from discovered instance
    match &selected {
        SelectedBackend::Systemd { unit, user } => {
            if cfg.systemd.server_dir.is_none()
                && let Some(dir) = SystemdBackend::query_working_dir(unit, *user).await
            {
                crate::config::hydrate_from_server_dir(cfg, &dir, cli_port_set);
            }
        }
        SelectedBackend::Local { cwd: Some(dir), .. } => {
            crate::config::hydrate_from_server_dir(cfg, dir, cli_port_set);
        }
        _ => {}
    }

    let rcon = Arc::new(Mutex::new(RconClient::new(
        cfg.rcon.host.clone(),
        cfg.rcon.port,
        cfg.rcon.password.clone(),
    )));

    let backend: Arc<dyn ServerBackend> = match selected {
        SelectedBackend::Docker(container) => Arc::new(DockerBackend::connect(container)?),
        SelectedBackend::Systemd { unit, user } => Arc::new(SystemdBackend::new(
            unit,
            user,
            cfg.systemd.server_dir.clone(),
            cfg.systemd.backup_cmd.clone(),
        )),
        SelectedBackend::Local { pid, cwd } => Arc::new(LocalProcessBackend::new(
            pid,
            cwd.or_else(|| cfg.systemd.server_dir.clone()),
            Arc::clone(&rcon),
        )),
        SelectedBackend::Remote => Arc::new(RemoteBackend::new(
            &cfg.rcon.host,
            cfg.rcon.port,
            Arc::clone(&rcon),
        )),
    };

    Ok((backend, rcon))
}

async fn pick_from_discovery(force_pick: bool) -> Result<SelectedBackend> {
    let instances = discover_all().await;
    if instances.is_empty() {
        return Ok(SelectedBackend::Remote);
    }

    let chosen_idx = if force_pick || instances.len() > 1 {
        pick_instance_interactive(&instances)?
    } else {
        Some(0)
    };

    let Some(idx) = chosen_idx else {
        return Ok(SelectedBackend::Remote);
    };

    Ok(match &instances[idx].source {
        InstanceSource::Docker { container, .. } => SelectedBackend::Docker(container.clone()),
        InstanceSource::Systemd { unit, user } => SelectedBackend::Systemd {
            unit: unit.clone(),
            user: *user,
        },
        InstanceSource::LocalProcess { pid, cwd } => SelectedBackend::Local {
            pid: *pid,
            cwd: cwd.clone(),
        },
    })
}

const TAIL_WINDOW_BYTES: u64 = 65_536;

/// Read the last `max_lines` lines of a file by seeking to its final 64 KiB only.
pub async fn tail_file_lines(path: &std::path::Path, max_lines: usize) -> Result<Vec<String>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let mut file = tokio::fs::File::open(path).await?;
    let len = file.metadata().await?.len();
    let start = len.saturating_sub(TAIL_WINDOW_BYTES);
    file.seek(std::io::SeekFrom::Start(start)).await?;

    let mut buf = Vec::with_capacity((len - start) as usize);
    file.read_to_end(&mut buf).await?;

    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        // First line is most likely cut in half by the seek.
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(max_lines);
    Ok(lines[skip..].iter().map(|l| (*l).to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tails_only_last_lines_of_large_file() {
        let path = std::env::temp_dir().join(format!("craftop-tail-{}.log", std::process::id()));
        let content: String = (0..5000).map(|i| format!("line number {i:05}\n")).collect();
        assert!(content.len() as u64 > TAIL_WINDOW_BYTES);
        tokio::fs::write(&path, &content).await.unwrap();

        let out = tail_file_lines(&path, 3).await.unwrap();
        let _ = tokio::fs::remove_file(&path).await;

        assert_eq!(
            out,
            vec![
                "line number 04997",
                "line number 04998",
                "line number 04999"
            ]
        );
    }
}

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

/// Resolve the active backend according to CLI flags, config file, and auto-detection.
pub async fn resolve_backend(
    cfg: &AppConfig,
    args: &CliArgs,
    rcon: Arc<Mutex<RconClient>>,
) -> Result<Arc<dyn ServerBackend>> {
    match cfg.general.backend {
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
            Ok(Arc::new(DockerBackend::connect(container)?))
        }
        BackendKind::Systemd => {
            let (unit, user) = match &cfg.systemd.unit {
                Some(u) => (u.clone(), cfg.systemd.user),
                None => SystemdBackend::detect_minecraft_unit()
                    .await
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "no systemd unit specified (use `--unit <name>` or set `[systemd].unit`)"
                        )
                    })?,
            };
            Ok(Arc::new(SystemdBackend::new(
                unit,
                user,
                cfg.systemd.server_dir.clone(),
                cfg.systemd.backup_cmd.clone(),
            )))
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
            Ok(Arc::new(LocalProcessBackend::new(pid, cwd, rcon)))
        }
        BackendKind::Remote => Ok(Arc::new(RemoteBackend::new(
            &cfg.rcon.host,
            cfg.rcon.port,
            rcon,
        ))),
        BackendKind::Auto => {
            if !args.pick {
                if let Some(container) = &cfg.docker.container {
                    return Ok(Arc::new(DockerBackend::connect(container.clone())?));
                }
                if let Some(unit) = &cfg.systemd.unit {
                    return Ok(Arc::new(SystemdBackend::new(
                        unit.clone(),
                        cfg.systemd.user,
                        cfg.systemd.server_dir.clone(),
                        cfg.systemd.backup_cmd.clone(),
                    )));
                }
                if args.rcon_host.is_some() || args.rcon_password.is_some() {
                    return Ok(Arc::new(RemoteBackend::new(
                        &cfg.rcon.host,
                        cfg.rcon.port,
                        rcon,
                    )));
                }
            }

            let instances = discover_all().await;
            if instances.is_empty() {
                return Ok(Arc::new(RemoteBackend::new(
                    &cfg.rcon.host,
                    cfg.rcon.port,
                    rcon,
                )));
            }

            let chosen_idx = if args.pick || instances.len() > 1 {
                pick_instance_interactive(&instances)?
            } else {
                Some(0)
            };

            let Some(idx) = chosen_idx else {
                return Ok(Arc::new(RemoteBackend::new(
                    &cfg.rcon.host,
                    cfg.rcon.port,
                    rcon,
                )));
            };

            match &instances[idx].source {
                InstanceSource::Docker { container, .. } => {
                    Ok(Arc::new(DockerBackend::connect(container.clone())?))
                }
                InstanceSource::Systemd { unit, user } => Ok(Arc::new(SystemdBackend::new(
                    unit.clone(),
                    *user,
                    cfg.systemd.server_dir.clone(),
                    cfg.systemd.backup_cmd.clone(),
                ))),
                InstanceSource::LocalProcess { pid, cwd } => {
                    Ok(Arc::new(LocalProcessBackend::new(*pid, cwd.clone(), rcon)))
                }
            }
        }
    }
}

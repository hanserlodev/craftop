//! Server backends: Docker (`itzg/minecraft-server`), systemd, and remote RCON.

pub mod docker;
pub mod remote;
pub mod systemd;

use crate::config::BackendKind;
use anyhow::Result;
use async_trait::async_trait;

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

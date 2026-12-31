//! Pure remote RCON backend (network-only, no local host access required).

use crate::backend::{ProcessMetrics, ServerBackend, ServiceStatus};
use crate::config::BackendKind;
use crate::rcon::RconClient;
use anyhow::{Result, bail};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct RemoteBackend {
    target: String,
    rcon: Arc<Mutex<RconClient>>,
}

impl RemoteBackend {
    pub fn new(host: &str, port: u16, rcon: Arc<Mutex<RconClient>>) -> Self {
        Self {
            target: format!("{host}:{port}"),
            rcon,
        }
    }
}

#[async_trait]
impl ServerBackend for RemoteBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Remote
    }

    fn label(&self) -> String {
        format!("remote ({})", self.target)
    }

    async fn status(&self) -> Result<ServiceStatus> {
        let client = self.rcon.lock().await;
        if client.is_connected() {
            Ok(ServiceStatus::Online { uptime: None })
        } else {
            Ok(ServiceStatus::Offline)
        }
    }

    async fn metrics(&self) -> Result<ProcessMetrics> {
        // Remote RCON does not expose host OS /proc or JVM heap metrics
        Ok(ProcessMetrics::default())
    }

    async fn tail_logs(&self, _lines: usize) -> Result<Vec<String>> {
        // Remote RCON does not stream server log files; console shows RCON output
        Ok(Vec::new())
    }

    async fn start(&self) -> Result<()> {
        bail!("start is not supported on remote RCON backend")
    }

    async fn stop(&self) -> Result<()> {
        let mut client = self.rcon.lock().await;
        client.send("stop").await?;
        Ok(())
    }

    async fn restart(&self) -> Result<()> {
        bail!("restart is not supported on remote RCON backend")
    }

    async fn run_backup(&self) -> Result<String> {
        bail!("backup is not supported on remote RCON backend")
    }
}

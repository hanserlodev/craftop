//! Local standalone Java Minecraft process backend (works for screen/tmux/manual `java -jar` servers).

use crate::backend::systemd::{format_uptime, query_jcmd_heap};
use crate::backend::{ProcessMetrics, ServerBackend, ServiceStatus};
use crate::config::BackendKind;
use crate::rcon::RconClient;
use anyhow::{Result, bail};
use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::Arc;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::Mutex;

pub struct LocalProcessBackend {
    pid: u32,
    server_dir: Option<PathBuf>,
    rcon: Arc<Mutex<RconClient>>,
    sys: Mutex<System>,
}

impl LocalProcessBackend {
    pub fn new(pid: u32, server_dir: Option<PathBuf>, rcon: Arc<Mutex<RconClient>>) -> Self {
        Self {
            pid,
            server_dir,
            rcon,
            sys: Mutex::new(System::new()),
        }
    }
}

#[async_trait]
impl ServerBackend for LocalProcessBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Local
    }

    fn label(&self) -> String {
        format!("local (PID {})", self.pid)
    }

    async fn status(&self) -> Result<ServiceStatus> {
        let pid = Pid::from_u32(self.pid);
        let mut sys = self.sys.lock().await;
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing(),
        );
        match sys.process(pid) {
            Some(proc_info) => {
                let uptime = Some(format_uptime(proc_info.run_time()));
                Ok(ServiceStatus::Online { uptime })
            }
            None => Ok(ServiceStatus::Offline),
        }
    }

    async fn metrics(&self) -> Result<ProcessMetrics> {
        let pid = Pid::from_u32(self.pid);
        let (cpu_percent, rss_bytes) = {
            let mut sys = self.sys.lock().await;
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_cpu().with_memory(),
            );
            match sys.process(pid) {
                Some(p) => (Some(p.cpu_usage()), Some(p.memory())),
                None => (None, None),
            }
        };

        let (heap_used_bytes, heap_max_bytes) =
            query_jcmd_heap(self.pid).await.unwrap_or((None, None));

        Ok(ProcessMetrics {
            cpu_percent,
            rss_bytes,
            heap_used_bytes,
            heap_max_bytes,
            net_rx_bytes: None,
            net_tx_bytes: None,
            pid: Some(self.pid),
        })
    }

    async fn tail_logs(&self, lines: usize) -> Result<Vec<String>> {
        if let Some(dir) = &self.server_dir {
            let latest = dir.join("logs").join("latest.log");
            if latest.exists() {
                let raw = tokio::fs::read_to_string(&latest).await?;
                let all: Vec<&str> = raw.lines().collect();
                let start = all.len().saturating_sub(lines);
                return Ok(all[start..].iter().map(|s| (*s).to_string()).collect());
            }
        }
        Ok(Vec::new())
    }

    async fn start(&self) -> Result<()> {
        bail!("start is not supported for standalone local PIDs (use systemd or Docker)")
    }

    async fn stop(&self) -> Result<()> {
        let mut client = self.rcon.lock().await;
        client.send("stop").await?;
        Ok(())
    }

    async fn restart(&self) -> Result<()> {
        bail!("restart is not supported for standalone local PIDs (use systemd or Docker)")
    }

    async fn run_backup(&self) -> Result<String> {
        bail!("backup is not configured for standalone local PIDs")
    }
}

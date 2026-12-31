//! Docker backend using `bollard` over the local Docker socket (`/var/run/docker.sock`).
//! Supports `itzg/minecraft-server` and any standard Minecraft container.

use crate::backend::systemd::format_uptime;
use crate::backend::{ProcessMetrics, ServerBackend, ServiceStatus};
use crate::config::BackendKind;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use bollard::Docker;
use bollard::container::{
    InspectContainerOptions, ListContainersOptions, LogOutput, LogsOptions, MemoryStatsStats,
    RestartContainerOptions, StartContainerOptions, StatsOptions, StopContainerOptions,
};
use bollard::secret::ContainerStateStatusEnum;
use futures_util::StreamExt;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct DockerBackend {
    docker: Docker,
    container: String,
    /// Previous `(container_cpu_total, system_cpu)` sample for delta computation.
    prev_cpu: tokio::sync::Mutex<Option<(u64, u64)>>,
}

impl DockerBackend {
    pub fn connect(container: String) -> Result<Self> {
        let docker = Docker::connect_with_local_defaults()
            .context("failed to connect to local Docker daemon")?;
        Ok(Self {
            docker,
            container,
            prev_cpu: tokio::sync::Mutex::new(None),
        })
    }

    /// Auto-detect a container whose image or name contains `minecraft` (running preferred).
    pub async fn detect_minecraft_container() -> Option<String> {
        let docker = Docker::connect_with_local_defaults().ok()?;
        let containers = docker
            .list_containers(Some(ListContainersOptions::<String> {
                all: true,
                ..Default::default()
            }))
            .await
            .ok()?;

        let mut stopped_match: Option<String> = None;

        for c in containers {
            let image = c.image.unwrap_or_default().to_ascii_lowercase();
            let names = c.names.unwrap_or_default();
            let first_name = names
                .first()
                .map(|n| n.trim_start_matches('/').to_string())
                .unwrap_or_default();

            let is_mc = image.contains("minecraft")
                || first_name.to_ascii_lowercase().contains("minecraft");
            if !is_mc || first_name.is_empty() {
                continue;
            }

            if c.state.as_deref() == Some("running") {
                return Some(first_name);
            }
            if stopped_match.is_none() {
                stopped_match = Some(first_name);
            }
        }

        stopped_match
    }
}

#[async_trait]
impl ServerBackend for DockerBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Docker
    }

    fn label(&self) -> String {
        format!("docker ({})", self.container)
    }

    async fn status(&self) -> Result<ServiceStatus> {
        let info = self
            .docker
            .inspect_container(&self.container, None::<InspectContainerOptions>)
            .await
            .with_context(|| format!("failed to inspect container '{}'", self.container))?;

        let Some(state) = info.state else {
            return Ok(ServiceStatus::Unknown("no state".to_string()));
        };

        if state.running == Some(true) {
            let uptime = state
                .started_at
                .as_deref()
                .and_then(parse_rfc3339_utc_secs)
                .and_then(elapsed_since_epoch_secs)
                .map(format_uptime);
            return Ok(ServiceStatus::Online { uptime });
        }

        if state.status == Some(ContainerStateStatusEnum::PAUSED) {
            return Ok(ServiceStatus::Sleeping);
        }

        Ok(ServiceStatus::Offline)
    }

    async fn metrics(&self) -> Result<ProcessMetrics> {
        let mut stream = self.docker.stats(
            &self.container,
            Some(StatsOptions {
                stream: false,
                one_shot: true,
            }),
        );

        let Some(first) = stream.next().await else {
            return Ok(ProcessMetrics::default());
        };
        let stats = first.context("failed to read Docker container stats")?;

        let cur_cpu = stats.cpu_stats.cpu_usage.total_usage;
        let cur_sys = stats.cpu_stats.system_cpu_usage.unwrap_or(0);
        let online = stats.cpu_stats.online_cpus.unwrap_or(1);
        let cpu_percent = {
            let mut prev = self.prev_cpu.lock().await;
            let pct = match *prev {
                Some((pc, ps)) => compute_docker_cpu_percent(cur_cpu, pc, cur_sys, ps, online),
                None if stats.precpu_stats.cpu_usage.total_usage > 0 => compute_docker_cpu_percent(
                    cur_cpu,
                    stats.precpu_stats.cpu_usage.total_usage,
                    cur_sys,
                    stats.precpu_stats.system_cpu_usage.unwrap_or(0),
                    online,
                ),
                None => None,
            };
            *prev = Some((cur_cpu, cur_sys));
            pct
        };

        let rss_bytes = stats.memory_stats.usage.map(|usage| {
            let cache = match stats.memory_stats.stats {
                Some(MemoryStatsStats::V1(v1)) => v1.cache,
                Some(MemoryStatsStats::V2(v2)) => v2.inactive_file,
                None => 0,
            };
            usage.saturating_sub(cache)
        });

        let (net_rx_bytes, net_tx_bytes) = match stats.networks {
            Some(nets) => {
                let (rx, tx) = nets.values().fold((0u64, 0u64), |(rx, tx), n| {
                    (rx.saturating_add(n.rx_bytes), tx.saturating_add(n.tx_bytes))
                });
                (Some(rx), Some(tx))
            }
            None => (None, None),
        };

        Ok(ProcessMetrics {
            cpu_percent,
            rss_bytes,
            heap_used_bytes: None,
            heap_max_bytes: stats.memory_stats.limit,
            net_rx_bytes,
            net_tx_bytes,
            pid: None,
        })
    }

    async fn tail_logs(&self, lines: usize) -> Result<Vec<String>> {
        let mut stream = self.docker.logs(
            &self.container,
            Some(LogsOptions::<String> {
                stdout: true,
                stderr: true,
                tail: lines.to_string(),
                ..Default::default()
            }),
        );

        let mut out = Vec::new();
        while let Some(chunk) = stream.next().await {
            let msg = match chunk {
                Ok(LogOutput::StdOut { message })
                | Ok(LogOutput::StdErr { message })
                | Ok(LogOutput::Console { message }) => message,
                Ok(LogOutput::StdIn { .. }) | Err(_) => continue,
            };
            let text = String::from_utf8_lossy(&msg);
            for line in text.lines() {
                let trimmed = line.trim_end();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
        }

        Ok(out)
    }

    async fn start(&self) -> Result<()> {
        self.docker
            .start_container(&self.container, None::<StartContainerOptions<String>>)
            .await
            .with_context(|| format!("failed to start container '{}'", self.container))?;
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.docker
            .stop_container(&self.container, Some(StopContainerOptions { t: 30 }))
            .await
            .with_context(|| format!("failed to stop container '{}'", self.container))?;
        Ok(())
    }

    async fn restart(&self) -> Result<()> {
        self.docker
            .restart_container(&self.container, Some(RestartContainerOptions { t: 30 }))
            .await
            .with_context(|| format!("failed to restart container '{}'", self.container))?;
        Ok(())
    }

    async fn run_backup(&self) -> Result<String> {
        bail!("backup is not configured for Docker backend yet")
    }
}

pub fn compute_docker_cpu_percent(
    cpu_total: u64,
    precpu_total: u64,
    system_cpu: u64,
    presystem_cpu: u64,
    online_cpus: u64,
) -> Option<f32> {
    let cpu_delta = cpu_total.checked_sub(precpu_total)?;
    let system_delta = system_cpu.checked_sub(presystem_cpu)?;
    if system_delta == 0 {
        return Some(0.0);
    }
    let cpus = online_cpus.max(1) as f64;
    let pct = (cpu_delta as f64 / system_delta as f64) * cpus * 100.0;
    Some(pct as f32)
}

fn elapsed_since_epoch_secs(started_epoch: u64) -> Option<u64> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    now.checked_sub(started_epoch)
}

/// Minimal RFC3339 UTC timestamp parser (`YYYY-MM-DDTHH:MM:SS...Z`) -> Unix seconds.
pub fn parse_rfc3339_utc_secs(ts: &str) -> Option<u64> {
    if ts.len() < 19 || !ts.ends_with('Z') {
        return None;
    }
    let year: i64 = ts.get(0..4)?.parse().ok()?;
    let month: i64 = ts.get(5..7)?.parse().ok()?;
    let day: i64 = ts.get(8..10)?.parse().ok()?;
    let hour: i64 = ts.get(11..13)?.parse().ok()?;
    let min: i64 = ts.get(14..16)?.parse().ok()?;
    let sec: i64 = ts.get(17..19)?.parse().ok()?;

    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    // Howard Hinnant's civil_from_days inverse (days since 1970-01-01)
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;

    let total_secs = days * 86_400 + hour * 3_600 + min * 60 + sec;
    u64::try_from(total_secs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_docker_cpu_percentage() {
        let pct =
            compute_docker_cpu_percent(150_000_000, 100_000_000, 1_000_000_000, 0, 4).unwrap();
        assert!((pct - 20.0).abs() < 0.01);
    }

    #[test]
    fn parses_rfc3339_utc_timestamp() {
        assert_eq!(parse_rfc3339_utc_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_utc_secs("2025-01-01T00:00:00.123456789Z"),
            Some(1_735_689_600)
        );
    }
}

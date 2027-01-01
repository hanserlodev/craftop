//! systemd backend: unit lifecycle via `systemctl`, `/proc` CPU & RSS via `sysinfo`,
//! JVM heap via `jcmd GC.heap_info`, `latest.log` / `journalctl` tailing, and backup command.

use crate::backend::{ProcessMetrics, ServerBackend, ServiceStatus};
use crate::config::BackendKind;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use std::path::PathBuf;
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::time::timeout;

const CMD_TIMEOUT: Duration = Duration::from_secs(5);
const JCMD_TIMEOUT: Duration = Duration::from_millis(1500);
const BACKUP_TIMEOUT: Duration = Duration::from_secs(300);

pub struct SystemdBackend {
    unit: String,
    user: bool,
    server_dir: Option<PathBuf>,
    backup_cmd: Option<String>,
    sys: Mutex<System>,
}

impl SystemdBackend {
    pub fn new(
        unit: String,
        user: bool,
        server_dir: Option<PathBuf>,
        backup_cmd: Option<String>,
    ) -> Self {
        Self {
            unit,
            user,
            server_dir,
            backup_cmd,
            sys: Mutex::new(System::new()),
        }
    }

    /// Detect whether `unit` exists in system scope or `--user` scope.
    /// Prefers `preferred_user` first, falling back to the other scope if `LoadState=not-found`.
    pub async fn resolve_unit_scope(unit: &str, preferred_user: bool) -> bool {
        for user in [preferred_user, !preferred_user] {
            let mut cmd = Command::new("systemctl");
            if user {
                cmd.arg("--user");
            }
            cmd.args(["show", unit, "--property=LoadState"]);
            if let Ok(Ok(out)) = timeout(Duration::from_secs(2), cmd.output()).await
                && out.status.success()
            {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if stdout.lines().any(|l| l.trim() == "LoadState=loaded") {
                    return user;
                }
            }
        }
        preferred_user
    }

    /// Query `WorkingDirectory` of a systemd unit so `craftop` can auto-hydrate `server.properties` & logs.
    pub async fn query_working_dir(unit: &str, user: bool) -> Option<PathBuf> {
        let mut cmd = Command::new("systemctl");
        if user {
            cmd.arg("--user");
        }
        cmd.args(["show", unit, "--property=WorkingDirectory"]);

        let out = timeout(Duration::from_secs(2), cmd.output())
            .await
            .ok()?
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some(val) = line.strip_prefix("WorkingDirectory=") {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    let path = PathBuf::from(trimmed);
                    if path.is_dir() {
                        return Some(path);
                    }
                }
            }
        }
        None
    }

    /// Auto-detect a systemd unit (`--user` first, then system) matching `*minecraft*`.
    pub async fn detect_minecraft_unit() -> Option<(String, bool)> {
        for user in [true, false] {
            let mut cmd = Command::new("systemctl");
            if user {
                cmd.arg("--user");
            }
            cmd.args([
                "list-unit-files",
                "--type=service",
                "--no-legend",
                "--no-pager",
            ]);

            let Ok(Ok(out)) = timeout(Duration::from_secs(2), cmd.output()).await else {
                continue;
            };
            if !out.status.success() {
                continue;
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                let Some(unit_name) = line.split_whitespace().next() else {
                    continue;
                };
                let lower = unit_name.to_ascii_lowercase();
                if lower.contains("minecraft") && lower.ends_with(".service") {
                    let clean = unit_name.trim_end_matches(".service").to_string();
                    return Some((clean, user));
                }
            }
        }
        None
    }

    async fn run_systemctl(&self, args: &[&str]) -> Result<String> {
        let mut cmd = Command::new("systemctl");
        if self.user {
            cmd.arg("--user");
        }
        cmd.args(args);

        let output = timeout(CMD_TIMEOUT, cmd.output())
            .await
            .context("systemctl timed out")?
            .context("failed to execute systemctl")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            bail!("systemctl {:?} failed: {stderr}", args);
        }

        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    async fn query_props(&self) -> Result<SystemdProps> {
        let out = self
            .run_systemctl(&[
                "show",
                &self.unit,
                "--property=ActiveState,SubState,MainPID,ActiveEnterTimestampMonotonic",
            ])
            .await?;
        Ok(parse_systemctl_show(&out))
    }
}

#[async_trait]
impl ServerBackend for SystemdBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Systemd
    }

    fn label(&self) -> String {
        let scope = if self.user { "user" } else { "system" };
        format!("systemd:{scope} ({})", self.unit)
    }

    async fn status(&self) -> Result<ServiceStatus> {
        let props = self.query_props().await?;
        match props.active_state.as_str() {
            "active" => {
                let uptime = props
                    .active_enter_monotonic_us
                    .and_then(compute_uptime_from_monotonic_us)
                    .map(format_uptime);
                Ok(ServiceStatus::Online { uptime })
            }
            "inactive" | "failed" | "deactivating" => Ok(ServiceStatus::Offline),
            other => Ok(ServiceStatus::Unknown(other.to_string())),
        }
    }

    async fn metrics(&self) -> Result<ProcessMetrics> {
        let props = self.query_props().await?;
        let Some(pid_u32) = props.main_pid.filter(|&p| p > 0) else {
            return Ok(ProcessMetrics::default());
        };

        let pid = Pid::from_u32(pid_u32);
        let (cpu_percent, rss_bytes) = {
            let mut sys = self.sys.lock().await;
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_cpu().with_memory(),
            );
            match sys.process(pid) {
                Some(proc_info) => (Some(proc_info.cpu_usage()), Some(proc_info.memory())),
                None => (None, None),
            }
        };

        let (heap_used_bytes, heap_max_bytes) =
            query_jcmd_heap(pid_u32).await.unwrap_or((None, None));

        Ok(ProcessMetrics {
            cpu_percent,
            rss_bytes,
            heap_used_bytes,
            heap_max_bytes,
            net_rx_bytes: None,
            net_tx_bytes: None,
            pid: Some(pid_u32),
        })
    }

    async fn tail_logs(&self, lines: usize) -> Result<Vec<String>> {
        if let Some(dir) = &self.server_dir {
            let latest = dir.join("logs").join("latest.log");
            if latest.exists() {
                return crate::backend::tail_file_lines(&latest, lines).await;
            }
        }

        let mut cmd = Command::new("journalctl");
        if self.user {
            cmd.arg("--user");
        }
        cmd.args([
            "-u",
            &self.unit,
            "-n",
            &lines.to_string(),
            "--no-pager",
            "-o",
            "cat",
        ]);

        let output = timeout(CMD_TIMEOUT, cmd.output())
            .await
            .context("journalctl timed out")?
            .context("failed to execute journalctl")?;

        if !output.status.success() {
            return Ok(Vec::new());
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(stdout.lines().map(ToString::to_string).collect())
    }

    async fn start(&self) -> Result<()> {
        self.run_systemctl(&["start", &self.unit]).await?;
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.run_systemctl(&["stop", &self.unit]).await?;
        Ok(())
    }

    async fn restart(&self) -> Result<()> {
        self.run_systemctl(&["restart", &self.unit]).await?;
        Ok(())
    }

    async fn run_backup(&self) -> Result<String> {
        let Some(cmd_str) = &self.backup_cmd else {
            bail!("backup_cmd is not configured under [systemd]");
        };

        let output = timeout(
            BACKUP_TIMEOUT,
            Command::new("sh").arg("-c").arg(cmd_str).output(),
        )
        .await
        .context("backup command timed out")?
        .context("failed to execute backup command")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            bail!("backup script exited with error: {stderr}");
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let summary = stdout
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("completed")
            .trim()
            .to_string();
        Ok(summary)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SystemdProps {
    pub active_state: String,
    pub sub_state: String,
    pub main_pid: Option<u32>,
    pub active_enter_monotonic_us: Option<u64>,
}

pub fn parse_systemctl_show(output: &str) -> SystemdProps {
    let mut props = SystemdProps::default();
    for line in output.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "ActiveState" => props.active_state = v.trim().to_string(),
            "SubState" => props.sub_state = v.trim().to_string(),
            "MainPID" => props.main_pid = v.trim().parse::<u32>().ok().filter(|&p| p > 0),
            "ActiveEnterTimestampMonotonic" => {
                props.active_enter_monotonic_us = v.trim().parse::<u64>().ok().filter(|&t| t > 0)
            }
            _ => {}
        }
    }
    props
}

fn compute_uptime_from_monotonic_us(enter_us: u64) -> Option<u64> {
    let raw = std::fs::read_to_string("/proc/uptime").ok()?;
    let boot_secs: f64 = raw.split_whitespace().next()?.parse().ok()?;
    let enter_secs = enter_us as f64 / 1_000_000.0;
    if boot_secs >= enter_secs {
        Some((boot_secs - enter_secs) as u64)
    } else {
        None
    }
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_secs = secs % 60;

    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {rem_secs}s")
    } else {
        format!("{rem_secs}s")
    }
}

pub async fn query_jcmd_heap(pid: u32) -> Option<(Option<u64>, Option<u64>)> {
    let output = timeout(
        JCMD_TIMEOUT,
        Command::new("jcmd")
            .args([&pid.to_string(), "GC.heap_info"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let (used, total) = parse_jcmd_heap_info(&stdout)?;
    Some((Some(used), Some(total)))
}

/// Parse JVM heap `(used_bytes, total_bytes)` from `jcmd <pid> GC.heap_info`.
/// Supports G1GC, ParallelGC, SerialGC, and ZGC output formats.
pub fn parse_jcmd_heap_info(output: &str) -> Option<(u64, u64)> {
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("heap") && lower.contains("used") {
            let used = extract_size_after_keyword(&lower, "used");
            let total = extract_size_after_keyword(&lower, "total")
                .or_else(|| extract_size_after_keyword(&lower, "capacity"));
            if let (Some(u), Some(t)) = (used, total) {
                return Some((u, t));
            }
        }
    }
    None
}

fn extract_size_after_keyword(line: &str, keyword: &str) -> Option<u64> {
    let idx = line.find(keyword)?;
    let rest = &line[idx + keyword.len()..];
    let token = rest
        .split(|c: char| c.is_whitespace() || c == ',' || c == ':')
        .find(|s| !s.is_empty())?;
    parse_jvm_size(token)
}

fn parse_jvm_size(token: &str) -> Option<u64> {
    let trimmed = token.trim().trim_end_matches(',');
    let (num_str, mult) = if let Some(n) = trimmed.strip_suffix('k') {
        (n, 1024u64)
    } else if let Some(n) = trimmed.strip_suffix('m') {
        (n, 1024u64 * 1024)
    } else if let Some(n) = trimmed.strip_suffix('g') {
        (n, 1024u64 * 1024 * 1024)
    } else {
        (trimmed, 1u64)
    };
    num_str.parse::<u64>().ok().map(|v| v.saturating_mul(mult))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_systemctl_show_output() {
        let raw = "ActiveState=active\nSubState=running\nMainPID=12345\nActiveEnterTimestampMonotonic=987654321\n";
        let props = parse_systemctl_show(raw);
        assert_eq!(props.active_state, "active");
        assert_eq!(props.sub_state, "running");
        assert_eq!(props.main_pid, Some(12345));
        assert_eq!(props.active_enter_monotonic_us, Some(987_654_321));
    }

    #[test]
    fn parses_g1gc_jcmd_heap_info() {
        let raw = "12345:\n garbage-first heap   total 4194304K, used 1823456K [0x0000000700000000, 0x0000000800000000)\n  region size 2048K\n";
        let (used, total) = parse_jcmd_heap_info(raw).unwrap();
        assert_eq!(used, 1_823_456 * 1024);
        assert_eq!(total, 4_194_304 * 1024);
    }

    #[test]
    fn parses_zgc_jcmd_heap_info() {
        let raw = "12345:\n ZHeap           used 1024M, capacity 4096M, max capacity 8192M\n";
        let (used, total) = parse_jcmd_heap_info(raw).unwrap();
        assert_eq!(used, 1024 * 1024 * 1024);
        assert_eq!(total, 4096 * 1024 * 1024);
    }

    #[test]
    fn formats_uptime_human_readable() {
        assert_eq!(format_uptime(42), "42s");
        assert_eq!(format_uptime(125), "2m 5s");
        assert_eq!(format_uptime(7_380), "2h 3m");
        assert_eq!(format_uptime(90_120), "1d 1h 2m");
    }
}

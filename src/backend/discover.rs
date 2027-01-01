//! Universal Minecraft instance discovery across Docker, systemd (--user & system),
//! and standalone local Java processes, plus an interactive CLI selector.

use anyhow::Result;
use bollard::Docker;
use bollard::container::ListContainersOptions;
use std::collections::HashSet;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tokio::process::Command;
use tokio::time::timeout;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstanceSource {
    Docker { container: String, image: String },
    Systemd { unit: String, user: bool },
    LocalProcess { pid: u32, cwd: Option<PathBuf> },
}

#[derive(Debug, Clone)]
pub struct DiscoveredInstance {
    pub source: InstanceSource,
    pub name: String,
    pub running: bool,
    pub detail: String,
}

impl DiscoveredInstance {
    pub fn kind_tag(&self) -> &'static str {
        match self.source {
            InstanceSource::Docker { .. } => "docker",
            InstanceSource::Systemd { user: true, .. } => "systemd:user",
            InstanceSource::Systemd { user: false, .. } => "systemd:sys",
            InstanceSource::LocalProcess { .. } => "local-jvm",
        }
    }
}

/// Discover all Minecraft server instances available on this host.
pub async fn discover_all() -> Vec<DiscoveredInstance> {
    let mut results = Vec::new();
    let mut claimed_pids: HashSet<u32> = HashSet::new();

    // 1. Docker containers
    for inst in discover_docker().await {
        results.push(inst);
    }

    // 2. systemd services (--user and system)
    for (inst, pid) in discover_systemd().await {
        if let Some(p) = pid {
            claimed_pids.insert(p);
        }
        results.push(inst);
    }

    // 3. Standalone local Java Minecraft processes (deduplicated against systemd PIDs)
    for inst in discover_local_processes(&claimed_pids) {
        results.push(inst);
    }

    // Sort running instances first
    results.sort_by(|a, b| b.running.cmp(&a.running).then_with(|| a.name.cmp(&b.name)));
    results
}

async fn discover_docker() -> Vec<DiscoveredInstance> {
    let Ok(docker) = Docker::connect_with_local_defaults() else {
        return Vec::new();
    };
    let Ok(containers) = docker
        .list_containers(Some(ListContainersOptions::<String> {
            all: true,
            ..Default::default()
        }))
        .await
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for c in containers {
        let image = c.image.unwrap_or_default();
        let name = c
            .names
            .unwrap_or_default()
            .first()
            .map(|n| n.trim_start_matches('/').to_string())
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }

        if !looks_like_mc_container(&name, &image) {
            continue;
        }

        let state = c.state.unwrap_or_else(|| "unknown".to_string());
        let running = state == "running";
        out.push(DiscoveredInstance {
            source: InstanceSource::Docker {
                container: name.clone(),
                image: image.clone(),
            },
            name,
            running,
            detail: format!("{image} ({state})"),
        });
    }
    out
}

async fn discover_systemd() -> Vec<(DiscoveredInstance, Option<u32>)> {
    let mut out = Vec::new();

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

        let Ok(Ok(output)) = timeout(Duration::from_secs(2), cmd.output()).await else {
            continue;
        };
        if !output.status.success() {
            continue;
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let Some(unit_file) = line.split_whitespace().next() else {
                continue;
            };
            if !unit_file.ends_with(".service") {
                continue;
            }
            let unit = unit_file.trim_end_matches(".service");
            if !looks_like_mc_unit(unit) {
                continue;
            }

            let (active, pid) = query_unit_state(unit, user).await;
            let running = active == "active";
            let scope = if user { "--user" } else { "system" };
            out.push((
                DiscoveredInstance {
                    source: InstanceSource::Systemd {
                        unit: unit.to_string(),
                        user,
                    },
                    name: unit.to_string(),
                    running,
                    detail: format!("systemctl {scope} ({active})"),
                },
                pid,
            ));
        }
    }

    out
}

async fn query_unit_state(unit: &str, user: bool) -> (String, Option<u32>) {
    let mut cmd = Command::new("systemctl");
    if user {
        cmd.arg("--user");
    }
    cmd.args(["show", unit, "--property=ActiveState,MainPID"]);

    let Ok(Ok(output)) = timeout(Duration::from_secs(2), cmd.output()).await else {
        return ("unknown".to_string(), None);
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut state = "unknown".to_string();
    let mut pid = None;
    for line in stdout.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "ActiveState" => state = v.trim().to_string(),
                "MainPID" => pid = v.trim().parse::<u32>().ok().filter(|&p| p > 0),
                _ => {}
            }
        }
    }
    (state, pid)
}

fn discover_local_processes(claimed_pids: &HashSet<u32>) -> Vec<DiscoveredInstance> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always),
    );

    let mut out = Vec::new();
    for (pid, proc_info) in sys.processes() {
        // Skip OS threads (e.g. JVM worker threads) so each server process appears once
        if proc_info.thread_kind().is_some() {
            continue;
        }
        let pid_u32 = pid.as_u32();
        if claimed_pids.contains(&pid_u32) {
            continue;
        }
        let name = proc_info.name().to_string_lossy().to_ascii_lowercase();
        if !name.contains("java") {
            continue;
        }

        let cmdline = proc_info
            .cmd()
            .iter()
            .map(|s| s.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");

        if !looks_like_mc_java_cmd(&cmdline) {
            continue;
        }

        let cwd = proc_info.cwd().map(|p| p.to_path_buf());
        let label = cwd
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("java-pid-{pid_u32}"));
        let detail = cwd
            .as_ref()
            .map(|p| format!("PID {pid_u32} — {}", p.display()))
            .unwrap_or_else(|| format!("PID {pid_u32}"));

        out.push(DiscoveredInstance {
            source: InstanceSource::LocalProcess { pid: pid_u32, cwd },
            name: label,
            running: true,
            detail,
        });
    }
    out
}

pub fn looks_like_mc_container(name: &str, image: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let i = image.to_ascii_lowercase();
    i.contains("minecraft")
        || i.contains("itzg/")
        || n.contains("minecraft")
        || n.starts_with("mc-")
        || n.starts_with("mc_")
        || n == "mc"
}

pub fn looks_like_mc_unit(unit: &str) -> bool {
    let u = unit.to_ascii_lowercase();
    // Skip sidecar/helper units
    if u.contains("playit")
        || u.contains("tailscale")
        || u.contains("lazymc")
        || u.contains("backup")
    {
        return false;
    }
    u.contains("minecraft")
        || u.starts_with("mc-")
        || u.starts_with("mc_")
        || (u.starts_with("mc") && u[2..].chars().next().is_some_and(|c| c.is_ascii_digit()))
}

pub fn looks_like_mc_java_cmd(cmdline: &str) -> bool {
    let lower = cmdline.to_ascii_lowercase();
    // Exclude Minecraft game clients (PrismLauncher, official launcher, MultiMC, etc.)
    if lower.contains("net.minecraft.client")
        || lower.contains("--accesstoken")
        || lower.contains("--assetindex")
        || lower.contains("prismlauncher")
        || lower.contains("multimc")
        || lower.contains("org.prismlauncher")
    {
        return false;
    }
    lower.contains("fabric-server")
        || lower.contains("paper-")
        || lower.contains("purpur-")
        || lower.contains("spigot")
        || lower.contains("forge")
        || lower.contains("neoforge")
        || lower.contains("minecraft_server")
        || (lower.contains("server.jar") && lower.contains("nogui"))
}

/// Print all discovered instances in a clean table for `--list`.
pub fn print_instances(instances: &[DiscoveredInstance]) {
    if instances.is_empty() {
        println!("No local Minecraft instances detected (Docker, systemd, or local JVM).");
        println!("Tip: connect to a remote server with:");
        println!("  craftop --backend remote --rcon-host <HOST> --rcon-password <PASS>");
        return;
    }

    println!("Detected Minecraft instances:");
    for (idx, inst) in instances.iter().enumerate() {
        let status = if inst.running { "ONLINE " } else { "OFFLINE" };
        println!(
            "  [{:>2}] {:<12} {:<20} {}  {}",
            idx + 1,
            inst.kind_tag(),
            inst.name,
            status,
            inst.detail
        );
    }
}

/// Prompt the user to pick one instance interactively from stdin.
pub fn pick_instance_interactive(instances: &[DiscoveredInstance]) -> Result<Option<usize>> {
    print_instances(instances);
    println!("  [ r] remote       Connect via RCON only");
    print!(
        "\nSelect instance [1-{}] (default 1, 'r' for remote): ",
        instances.len()
    );
    io::stdout().flush()?;

    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let trimmed = line.trim();

    if trimmed.is_empty() {
        return Ok(Some(0));
    }
    if trimmed.eq_ignore_ascii_case("r") || trimmed.eq_ignore_ascii_case("q") {
        return Ok(None);
    }
    if let Ok(num) = trimmed.parse::<usize>()
        && (1..=instances.len()).contains(&num)
    {
        return Ok(Some(num - 1));
    }

    Ok(Some(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_minecraft_units_and_skips_sidecars() {
        assert!(looks_like_mc_unit("minecraft"));
        assert!(looks_like_mc_unit("mc263"));
        assert!(looks_like_mc_unit("mc-fabric"));
        assert!(!looks_like_mc_unit("mc263-playit"));
        assert!(!looks_like_mc_unit("mc263-tailscale"));
        assert!(!looks_like_mc_unit("lazymc"));
        assert!(!looks_like_mc_unit("sshd"));
    }

    #[test]
    fn matches_minecraft_containers() {
        assert!(looks_like_mc_container(
            "smp",
            "itzg/minecraft-server:latest"
        ));
        assert!(looks_like_mc_container("mc-vanilla", "eclipse-temurin:21"));
        assert!(!looks_like_mc_container(
            "adguardhome",
            "adguard/adguardhome"
        ));
    }

    #[test]
    fn matches_minecraft_java_processes() {
        assert!(looks_like_mc_java_cmd(
            "java -Xmx4G -jar fabric-server-launch.jar nogui"
        ));
        assert!(looks_like_mc_java_cmd("java -jar paper-1.21.4.jar --nogui"));
        assert!(!looks_like_mc_java_cmd("java -jar jenkins.war"));
        assert!(!looks_like_mc_java_cmd(
            "java -Djava.library.path=/home/user/.local/share/PrismLauncher/natives net.minecraft.client.main.Main --accessToken xyz"
        ));
    }
}

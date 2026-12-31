//! Homelab extras collector: `lazymc`, `playit.gg`, `Tailscale` IP, and Minecraft port 25565 probe.

use crate::config::HomelabConfig;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::time::timeout;

#[derive(Debug, Clone)]
pub struct HomelabStatus {
    pub lazymc_state: Option<String>,
    pub playit_state: Option<String>,
    pub tailscale_ip: Option<String>,
    pub mc_port: u16,
    pub mc_port_open: bool,
}

impl Default for HomelabStatus {
    fn default() -> Self {
        Self {
            lazymc_state: None,
            playit_state: None,
            tailscale_ip: None,
            mc_port: 25565,
            mc_port_open: false,
        }
    }
}

pub async fn poll_homelab(
    cfg: &HomelabConfig,
    probe_host: &str,
    user_systemd: bool,
) -> HomelabStatus {
    let lazymc_state = match &cfg.lazymc_unit {
        Some(unit) => query_unit_active(unit, user_systemd).await,
        None => None,
    };

    let playit_state = match &cfg.playit_unit {
        Some(unit) => query_unit_active(unit, user_systemd).await,
        None => None,
    };

    let tailscale_ip = query_tailscale_ip().await;
    let addr = format!("{probe_host}:{}", cfg.mc_port);
    let mc_port_open = probe_tcp(&addr).await;

    HomelabStatus {
        lazymc_state,
        playit_state,
        tailscale_ip,
        mc_port: cfg.mc_port,
        mc_port_open,
    }
}

async fn query_unit_active(unit: &str, user: bool) -> Option<String> {
    for try_user in [user, !user] {
        let mut cmd = Command::new("systemctl");
        if try_user {
            cmd.arg("--user");
        }
        cmd.args(["is-active", unit]);

        if let Ok(Ok(out)) = timeout(Duration::from_millis(1200), cmd.output()).await {
            let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !state.is_empty() && state != "unknown" {
                return Some(state);
            }
        }
    }
    None
}

async fn query_tailscale_ip() -> Option<String> {
    let out = timeout(
        Duration::from_millis(1000),
        Command::new("tailscale").args(["ip", "-4"]).output(),
    )
    .await
    .ok()?
    .ok()?;

    if !out.status.success() {
        return None;
    }

    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

async fn probe_tcp(addr: &str) -> bool {
    timeout(Duration::from_millis(300), TcpStream::connect(addr))
        .await
        .is_ok_and(|res| res.is_ok())
}

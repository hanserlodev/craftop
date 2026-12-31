//! Background metric collectors: periodic RCON/backend polling, host/hwmon sensors,
//! world stats, homelab extras, history ring buffers, and command dispatch.

pub mod homelab;
pub mod host;
pub mod world;

use crate::backend::{ProcessMetrics, ServerBackend, ServiceStatus};
use crate::collectors::homelab::{HomelabStatus, poll_homelab};
use crate::collectors::host::{HostCollector, HostMetrics};
use crate::collectors::world::{WorldStats, scan_server_world};
use crate::config::AppConfig;
use crate::rcon::{PlayerList, RconClient, TpsReading, TpsTracker};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, mpsc, watch};

const HISTORY_LEN: usize = 60;
const MAX_CONSOLE_LINES: usize = 200;
const WORLD_SCAN_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleLineKind {
    Command,
    Response,
    Error,
    System,
    Log,
}

#[derive(Debug, Clone)]
pub struct ConsoleEntry {
    pub kind: ConsoleLineKind,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ServerSnapshot {
    pub server_name: String,
    pub backend_label: String,
    pub status: ServiceStatus,
    pub rcon_connected: bool,
    pub rcon_error: Option<String>,
    pub players: PlayerList,
    pub tps: Option<TpsReading>,
    pub tps_history: Vec<u64>,
    pub metrics: ProcessMetrics,
    pub host: HostMetrics,
    pub world: WorldStats,
    pub homelab: HomelabStatus,
    pub cpu_history: Vec<u64>,
    pub ram_history: Vec<u64>,
    pub server_logs: Vec<ConsoleEntry>,
    pub rcon_console: Vec<ConsoleEntry>,
}

impl ServerSnapshot {
    pub fn initial(server_name: String, backend_label: String) -> Self {
        Self {
            server_name,
            backend_label,
            status: ServiceStatus::Offline,
            rcon_connected: false,
            rcon_error: None,
            players: PlayerList::default(),
            tps: None,
            tps_history: Vec::with_capacity(HISTORY_LEN),
            metrics: ProcessMetrics::default(),
            host: HostMetrics::default(),
            world: WorldStats::default(),
            homelab: HomelabStatus::default(),
            cpu_history: Vec::with_capacity(HISTORY_LEN),
            ram_history: Vec::with_capacity(HISTORY_LEN),
            server_logs: Vec::new(),
            rcon_console: vec![ConsoleEntry {
                kind: ConsoleLineKind::System,
                text:
                    "craftop initialized — ':' RCON, '/' filter, Tab switch view, PgUp/PgDn scroll"
                        .to_string(),
            }],
        }
    }
}

#[derive(Debug, Clone)]
pub enum CollectorCommand {
    SendRcon(String),
    Start,
    Stop,
    Restart,
    Backup,
    RefreshNow,
}

pub struct CollectorHandle {
    pub snapshot_rx: watch::Receiver<ServerSnapshot>,
    pub cmd_tx: mpsc::UnboundedSender<CollectorCommand>,
}

pub fn spawn_collector(
    cfg: AppConfig,
    backend: Arc<dyn ServerBackend>,
    rcon: Arc<Mutex<RconClient>>,
) -> CollectorHandle {
    let initial = ServerSnapshot::initial(cfg.general.name.clone(), backend.label());
    let (snapshot_tx, snapshot_rx) = watch::channel(initial.clone());
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();

    tokio::spawn(async move {
        let mut state = initial;
        let mut tps_tracker = TpsTracker::new();
        let mut host_collector = HostCollector::new(cfg.homelab.hwmon_sensors);
        let mut last_world_scan: Option<Instant> = None;
        let mut tps_ring: VecDeque<u64> = VecDeque::with_capacity(HISTORY_LEN);
        let mut cpu_ring: VecDeque<u64> = VecDeque::with_capacity(HISTORY_LEN);
        let mut ram_ring: VecDeque<u64> = VecDeque::with_capacity(HISTORY_LEN);
        let mut logs_ring: VecDeque<ConsoleEntry> = VecDeque::with_capacity(MAX_CONSOLE_LINES);
        let mut rcon_ring: VecDeque<ConsoleEntry> = state.rcon_console.iter().cloned().collect();

        let refresh_ms = cfg.general.refresh_ms.max(500);
        let mut ticker = tokio::time::interval(Duration::from_millis(refresh_ms));

        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    poll_once(
                        &cfg,
                        &backend,
                        &rcon,
                        &mut tps_tracker,
                        &mut host_collector,
                        &mut last_world_scan,
                        &mut state,
                        &mut tps_ring,
                        &mut cpu_ring,
                        &mut ram_ring,
                        &mut logs_ring,
                    ).await;
                    let _ = snapshot_tx.send(state.clone());
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    match cmd {
                        CollectorCommand::SendRcon(raw_cmd) => {
                            let trimmed = raw_cmd.trim().to_string();
                            if trimmed.is_empty() {
                                continue;
                            }
                            push_console(&mut rcon_ring, ConsoleLineKind::Command, format!("> {trimmed}"));
                            let res = {
                                let mut client = rcon.lock().await;
                                client.send(&trimmed).await
                            };
                            match res {
                                Ok(output) => {
                                    state.rcon_connected = true;
                                    state.rcon_error = None;
                                    if output.trim().is_empty() {
                                        push_console(&mut rcon_ring, ConsoleLineKind::System, "(ok)".to_string());
                                    } else {
                                        for line in output.lines() {
                                            push_console(&mut rcon_ring, ConsoleLineKind::Response, line.to_string());
                                        }
                                    }
                                }
                                Err(err) => {
                                    state.rcon_connected = false;
                                    state.rcon_error = Some(err.to_string());
                                    push_console(&mut rcon_ring, ConsoleLineKind::Error, format!("RCON error: {err}"));
                                }
                            }
                            state.rcon_console = rcon_ring.iter().cloned().collect();
                            let _ = snapshot_tx.send(state.clone());
                        }
                        CollectorCommand::Start => {
                            run_lifecycle(&mut rcon_ring, "start", backend.start().await);
                            state.rcon_console = rcon_ring.iter().cloned().collect();
                            let _ = snapshot_tx.send(state.clone());
                        }
                        CollectorCommand::Stop => {
                            run_lifecycle(&mut rcon_ring, "stop", backend.stop().await);
                            state.rcon_console = rcon_ring.iter().cloned().collect();
                            let _ = snapshot_tx.send(state.clone());
                        }
                        CollectorCommand::Restart => {
                            run_lifecycle(&mut rcon_ring, "restart", backend.restart().await);
                            state.rcon_console = rcon_ring.iter().cloned().collect();
                            let _ = snapshot_tx.send(state.clone());
                        }
                        CollectorCommand::Backup => {
                            match backend.run_backup().await {
                                Ok(msg) => push_console(&mut rcon_ring, ConsoleLineKind::System, format!("backup: {msg}")),
                                Err(err) => push_console(&mut rcon_ring, ConsoleLineKind::Error, format!("backup failed: {err}")),
                            }
                            state.rcon_console = rcon_ring.iter().cloned().collect();
                            let _ = snapshot_tx.send(state.clone());
                        }
                        CollectorCommand::RefreshNow => {
                            poll_once(
                                &cfg,
                                &backend,
                                &rcon,
                                &mut tps_tracker,
                                &mut host_collector,
                                &mut last_world_scan,
                                &mut state,
                                &mut tps_ring,
                                &mut cpu_ring,
                                &mut ram_ring,
                                &mut logs_ring,
                            ).await;
                            let _ = snapshot_tx.send(state.clone());
                        }
                    }
                }
            }
        }
    });

    CollectorHandle {
        snapshot_rx,
        cmd_tx,
    }
}

#[allow(clippy::too_many_arguments)]
async fn poll_once(
    cfg: &AppConfig,
    backend: &Arc<dyn ServerBackend>,
    rcon: &Arc<Mutex<RconClient>>,
    tps_tracker: &mut TpsTracker,
    host_collector: &mut HostCollector,
    last_world_scan: &mut Option<Instant>,
    state: &mut ServerSnapshot,
    tps_ring: &mut VecDeque<u64>,
    cpu_ring: &mut VecDeque<u64>,
    ram_ring: &mut VecDeque<u64>,
    logs_ring: &mut VecDeque<ConsoleEntry>,
) {
    // 1. Poll RCON for players and TPS
    {
        let mut client = rcon.lock().await;
        match client.query_players().await {
            Ok(players) => {
                state.rcon_connected = true;
                state.rcon_error = None;
                state.players = players;

                if let Ok(Some(reading)) = tps_tracker.query_tps(&mut client).await {
                    let scaled = (reading.tps_1m * 10.0).round().clamp(0.0, 200.0) as u64;
                    push_ring(tps_ring, scaled);
                    state.tps = Some(reading);
                }
            }
            Err(err) => {
                state.rcon_connected = false;
                state.rcon_error = Some(err.to_string());
                state.players = PlayerList::default();
                state.tps = None;
                tps_tracker.reset();
            }
        }
    }

    // 2. Poll backend status and metrics
    match backend.status().await {
        Ok(status) => state.status = status,
        Err(err) => state.status = ServiceStatus::Unknown(err.to_string()),
    }

    if let Ok(metrics) = backend.metrics().await {
        if let Some(cpu) = metrics.cpu_percent {
            let scaled = (cpu * 10.0).round().clamp(0.0, 1000.0) as u64;
            push_ring(cpu_ring, scaled);
        }
        if let Some(rss) = metrics.rss_bytes {
            push_ring(ram_ring, rss / (1024 * 1024));
        }
        state.metrics = metrics;
    }

    if let Ok(logs) = backend.tail_logs(100).await
        && !logs.is_empty()
    {
        logs_ring.clear();
        for line in logs {
            push_console(logs_ring, ConsoleLineKind::Log, line);
        }
    }

    // 3. Host metrics (CPU, RAM, disk, hwmon) and homelab extras
    state.host = host_collector.poll();
    state.homelab = poll_homelab(&cfg.homelab, &cfg.rcon.host, cfg.systemd.user).await;

    // 4. Slow world scan (every 60s if server_dir is configured)
    if let Some(dir) = cfg.systemd.server_dir.clone() {
        let should_scan = last_world_scan
            .map(|t| t.elapsed() >= WORLD_SCAN_INTERVAL)
            .unwrap_or(true);
        if should_scan {
            *last_world_scan = Some(Instant::now());
            if let Ok(world) = tokio::task::spawn_blocking(move || scan_server_world(&dir)).await {
                state.world = world;
            }
        }
    }

    state.tps_history = tps_ring.iter().copied().collect();
    state.cpu_history = cpu_ring.iter().copied().collect();
    state.ram_history = ram_ring.iter().copied().collect();
    state.server_logs = logs_ring.iter().cloned().collect();
}

fn push_ring(ring: &mut VecDeque<u64>, val: u64) {
    if ring.len() >= HISTORY_LEN {
        ring.pop_front();
    }
    ring.push_back(val);
}

fn push_console(ring: &mut VecDeque<ConsoleEntry>, kind: ConsoleLineKind, text: String) {
    if ring.len() >= MAX_CONSOLE_LINES {
        ring.pop_front();
    }
    ring.push_back(ConsoleEntry { kind, text });
}

fn run_lifecycle(ring: &mut VecDeque<ConsoleEntry>, action: &str, result: anyhow::Result<()>) {
    match result {
        Ok(()) => push_console(
            ring,
            ConsoleLineKind::System,
            format!("{action}: command dispatched"),
        ),
        Err(err) => push_console(
            ring,
            ConsoleLineKind::Error,
            format!("{action} failed: {err}"),
        ),
    }
}

# Changelog

All notable changes to `craftop` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.4.0] - 2026-12-30

### Added
- **GitHub Actions CI** (`.github/workflows/ci.yml`): automated `rustfmt`, `clippy -D warnings`, and `cargo test` on every push and PR.
- **Automated static musl releases** (`.github/workflows/release.yml`): builds static `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` binaries with `.sha256` checksums on `v*` tags.
- **Open-source docs**: MIT `LICENSE`, `config.example.toml`, and full `README.md` with installation, usage, and keybinding tables.
- Unit tests for live case-insensitive log filtering.

### Changed
- Resolved all Clippy lints and compiler warnings (zero warnings under `cargo clippy --all-targets -- -D warnings`).

## [0.3.0] - 2026-12-30

### Added
- **Universal instance discovery & interactive picker** (`--list` / `-l`, `--pick` / `-p`): detects Docker containers, `systemd` (`--user` & system) units, and standalone local Java Minecraft server processes (excluding game clients like PrismLauncher/MultiMC), prompting the user when multiple instances exist.
- **Local JVM backend** (`--backend local`) for standalone `java -jar` servers running under `screen`/`tmux`.
- **Host & `hwmon` collector**: global CPU, host RAM, root disk usage, plus dynamic `/sys/class/hwmon` CPU temperature and fan RPM without hardcoded sensor indices.
- **World collector**: slow 60s background scan for world size, `.mca` region file count, and latest backup file.
- **Homelab extras collector**: `lazymc` and `playit.gg` unit status, `Tailscale` IPv4 detection, and fast TCP probe for port `25565`.
- **TUI enhancements**: `Host & Homelab` panel, live case-insensitive log filter (`/`), and responsive layout degradation on narrow terminals (`< 100` cols).

## [0.2.0] - 2026-12-30

### Added
- **`systemd` backend**: `systemctl [--user]` status & uptime, `/proc` CPU/RSS via `sysinfo`, JVM heap via `jcmd GC.heap_info`, `latest.log` / `journalctl` tailing, lifecycle actions, and `backup_cmd`.
- **Docker backend**: direct Docker socket integration via `bollard` (live CPU%, RSS, Net RX/TX, `logs`, `start`/`stop`/`restart`).
- **Auto-loading `server.properties`**: reads `rcon.port` and `rcon.password` automatically when omitted.
- **Confirmed TUI lifecycle controls**: `s` (Start), `x` (Stop), `R` (Restart), `b` (Backup) with double confirmation, plus uptime, JVM Heap, Net IO, and PID display.

## [0.1.0] - 2026-12-30

### Added
- Async Source RCON client (`tokio::net::TcpStream`) with auto-reconnection, `list` parsing, and universal dual TPS tracking (`/tps` on Paper/Spigot + `time query gametime` delta on Vanilla/Fabric).
- `ServerBackend` trait and `remote` RCON backend.
- Background collector loop (`watch::channel`) with sparkline history ring buffers.
- Base Catppuccin Mocha `btop`-style Ratatui TUI with TPS sparkline, player list, colorized console, and interactive RCON prompt (`:` / `c`).

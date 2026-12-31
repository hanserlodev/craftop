# craftop

> A fast, single-binary **`btop`-style TUI** in Rust for self-hosted Minecraft servers (Docker, `systemd`, and remote RCON).

## Features (v1 roadmap)

- **Universal real TPS**: supports `/tps` (Paper/Purpur/Spigot) with automatic fallback to `time query gametime` delta over RCON (works on **Vanilla & Fabric** with zero mods).
- **Multi-backend with auto-detection**:
  - **Docker** (`itzg/minecraft-server` stats, logs, lifecycle)
  - **`systemd`** (user/system units, `/proc` CPU & RSS, real JVM heap via `jcmd`, world size & backups)
  - **Remote RCON** (monitor any server over the network)
- **Homelab extras**: `lazymc` sleep status, Linux `hwmon` CPU temperature & fan RPM, `playit.gg` / Tailscale tunnel status.
- **Interactive TUI**: live sparklines (TPS, CPU, RAM), colorized log tail, interactive RCON prompt, and safe double-confirm lifecycle actions.

## Status

Work in progress — see [PLAN.md](PLAN.md) for the full architecture and implementation roadmap.

## Development

```bash
cargo run
```

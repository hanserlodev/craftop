# craftop

[![CI](https://github.com/hanserlodev/craftop/actions/workflows/ci.yml/badge.svg)](https://github.com/hanserlodev/craftop/actions/workflows/ci.yml)
[![Release](https://github.com/hanserlodev/craftop/actions/workflows/release.yml/badge.svg)](https://github.com/hanserlodev/craftop/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

> A fast, single-binary **`btop`-style TUI** in Rust for self-hosted Minecraft servers — supporting **Docker**, **`systemd`**, **standalone local JVMs**, and **remote RCON**.

## Features

- **Universal real TPS**: queries `/tps` on Paper/Purpur/Spigot and automatically falls back to `time query gametime` delta over RCON (works on **Vanilla & Fabric** with zero mods).
- **Universal instance discovery & interactive picker**:
  - Automatically discovers Docker containers, `systemd` (`--user` & system) services, and standalone local Java Minecraft servers (`screen`/`tmux`/`java -jar`), excluding desktop game clients.
  - Use `--list` (`-l`) to inspect all detected instances or `--pick` (`-p`) to choose interactively.
- **Multi-backend architecture**:
  - **Docker** (`bollard`): direct Docker socket stats (CPU%, RSS, Net RX/TX), `logs`, and lifecycle (`start`/`stop`/`restart`).
  - **`systemd`**: `systemctl [--user]` status & uptime, `/proc` CPU/RSS, real JVM heap via `jcmd GC.heap_info`, `latest.log` / `journalctl` tailing, and `backup_cmd`.
  - **Local JVM**: monitors any standalone `java -jar` Minecraft server process by PID.
  - **Remote RCON**: monitor any Minecraft server over the network with zero host access.
- **Homelab extras**: Linux `/sys/class/hwmon` CPU temperature & fan RPM, host CPU/RAM/disk, world size & `.mca` region count, `lazymc`, `playit.gg`, `Tailscale` IPv4, and port `25565` probe.
- **Interactive TUI**: Catppuccin Mocha palette, live TPS sparkline, live case-insensitive log filter (`/`), interactive RCON prompt (`:` / `c` with command history), and double-confirmed lifecycle actions.

## Installation

### From GitHub Releases (static Linux binary)

Download the latest tarball for `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl` from [GitHub Releases](https://github.com/hanserlodev/craftop/releases):

```bash
tar -xzf craftop-v0.5.0-x86_64-unknown-linux-musl.tar.gz
sudo mv craftop /usr/local/bin/
```

### Build from source

```bash
git clone https://github.com/hanserlodev/craftop.git
cd craftop
cargo install --path .
```

## Usage

```bash
# Auto-detect (prompts interactively if multiple instances are found)
craftop

# List all detected Minecraft instances (Docker, systemd, local JVM)
craftop --list

# Force interactive instance picker
craftop --pick

# Target a specific backend
craftop --backend docker --container minecraft
craftop --backend systemd --unit mc263
craftop --backend remote --rcon-host 127.0.0.1 --rcon-port 25575 --rcon-password secret
```

Copy [config.example.toml](config.example.toml) to `~/.config/craftop/config.toml` for persistent configuration. If `rcon.password` is omitted, `craftop` automatically reads `server.properties` when available.

## Keybindings

| Key | Action |
|---|---|
| `:` or `c` | Open interactive RCON prompt (`↑`/`↓` command history, `Enter` send, `Esc` cancel) |
| `/` | Filter console/logs live (`Enter` apply, `Esc` clear) |
| `Tab` | Switch console view (`All` / `Logs` / `RCON`) |
| `↑`/`↓`, `j`/`k`, `PgUp`/`PgDn`, `G` | Scroll console/logs (`G` or `End` resumes live tail) |
| `s` | Start server (double confirmation) |
| `x` | Stop server (double confirmation) |
| `R` | Restart server (double confirmation) |
| `b` | Run configured backup script (double confirmation) |
| `r` | Force immediate refresh |
| `q` or `Ctrl+C` | Quit |

## Development

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

See [PLAN.md](PLAN.md) for the architecture overview and [CHANGELOG.md](CHANGELOG.md) for release history.

## License

MIT — see [LICENSE](LICENSE).

# `craftop` — Plan de Arquitectura e Implementación (v1)

> Un `btop` en Rust para servidores de Minecraft self-hosted (Docker, systemd y RCON remoto), con soporte de homelab (`lazymc`, sensores `hwmon`, túneles `playit`/`Tailscale`).

---

## 1. Visión y Diferenciadores

La mayoría de TUIs de Minecraft son wrappers frágiles de un `.jar` local o solo muestran logs. `craftop` nace de dos prototipos reales en producción (`systemd` Fabric + Docker `itzg/minecraft-server` con `lazymc`) para resolver el caso de uso de **homelabs y VPS Linux por SSH**:

- **Binario único estático en Rust** (sin Python, sin Node, sin paneles web pesados).
- **TPS real universal:** soporta `/tps` (Paper/Purpur/Spigot) **y** fallback automático por delta de `time query gametime` vía RCON (funciona en **Vanilla y Fabric sin mods**).
- **Multi-backend con autodetección:** Docker (`itzg`), `systemd` (`--user` o sistema) y RCON puro remoto.
- **Métricas reales de JVM y host:** Heap usado (`jcmd GC.heap_info`) + RSS (`/proc`), CPU/RAM del proceso y del sistema, disco, tamaño del mundo y regiones `.mca`.
- **Extras de homelab integrados:** estado de `lazymc`, temperaturas/ventiladores (`/sys/class/hwmon`) y túneles `playit.gg` / `Tailscale`.
- **UI estilo `btop` (Ratatui):** sparklines históricas (TPS, CPU, RAM), consola RCON interactiva, visor de logs con colores y acciones protegidas con confirmación (`start`, `stop`, `restart`, `backup`).

---

## 2. Stack Técnico (Crates)

| Responsabilidad | Crate | Motivo |
|---|---|---|
| TUI / Rendering | `ratatui` + `crossterm` | Estándar moderno en Rust, soporte 24-bit, braille/sparklines |
| Runtime Async | `tokio` | Polling no bloqueante (RCON, Docker, `/proc`, logs, UI a 60 FPS) |
| CLI & Args | `clap` (derive) | Flags limpios (`--backend`, `--config`, `--rcon`, `--container`) |
| Configuración | `serde` + `toml` + `directories` | `~/.config/craftop/config.toml` con autodetección si no existe |
| Docker API | `bollard` (o CLI fallback) | Acceso directo al socket `/var/run/docker.sock` sin spawnear procesos |
| Sistema (`/proc`) | `sysinfo` + lectura directa `/sys/class/hwmon` | CPU, RAM, procesos, disco y sensores Linux |
| Errores / Logging | `anyhow` + `tracing` | Diagnóstico limpio sin ensuciar la TUI |
| Protocolo RCON | Implementación propia async (`tokio::net::TcpStream`) | ~120 líneas, cero dependencias abandonadas, control total de timeouts y reconexión |

---

## 3. Arquitectura de Módulos

```text
src/
├── main.rs              # CLI (clap), carga config, arranque tokio + TUI
├── config.rs            # Config TOML + autodetección de backend
├── rcon.rs              # Cliente Source RCON async + cálculo TPS (Paper + gametime)
├── backend/
│   ├── mod.rs           # Trait ServerBackend + tipos unificados (ServerSnapshot)
│   ├── docker.rs        # Backend Docker (itzg/minecraft-server, stats, logs, lifecycle)
│   ├── systemd.rs       # Backend systemd (user/system, /proc, jcmd heap, backups)
│   └── remote.rs        # Backend RCON puro (solo red, sin acceso al host)
├── collectors/
│   ├── mod.rs           # Orquestador de tareas periódicas (tokio::spawn + watch channel)
│   ├── host.rs          # CPU/RAM/Disco sistema + sensores hwmon (temp, fan RPM)
│   ├── world.rs         # Tamaño del mundo, conteo .mca y último backup (hilo lento 60s)
│   └── homelab.rs       # Estado lazymc, túneles playit.gg, Tailscale IP y puerto 25565
└── ui/
    ├── mod.rs           # Loop principal Ratatui + manejo de teclado y confirmaciones
    ├── theme.rs         # Paleta estilo btop / Catppuccin
    └── widgets/
        ├── header.rs    # Nombre del server, backend activo, reloj, estado ONLINE/SLEEP
        ├── perf.rs      # TPS + CPU + RAM con sparklines históricas y barras
        ├── host.rs      # Estado, uptime, lazymc, temp/fan, red/túneles, disco
        ├── players.rs   # Lista de jugadores, whitelist, mundo, último backup
        └── logs.rs      # Tail de latest.log / docker logs con resaltado + prompt RCON
```

---

## 4. Diseño del Trait `ServerBackend`

Cada backend implementa una interfaz común para que la UI no sepa si está mirando un contenedor Docker, un servicio `systemd` o un servidor remoto:

```rust
#[async_trait]
pub trait ServerBackend: Send + Sync {
    fn kind(&self) -> BackendKind;
    async fn status(&self) -> Result<ServiceStatus>; // Online, Sleeping (lazymc), Offline
    async fn metrics(&self) -> Result<ProcessMetrics>; // CPU%, RSS, JVM Heap, Net IO, PID
    async fn tail_logs(&self, lines: usize) -> Result<Vec<String>>;
    async fn start(&self) -> Result<()>;
    async fn stop(&self) -> Result<()>;
    async fn restart(&self) -> Result<()>;
    async fn run_backup(&self) -> Result<String>; // opcional
}
```

### Autodetección (cuando el usuario corre `craftop` sin flags)
1. Si existe `~/.config/craftop/config.toml` → usar el perfil por defecto.
2. Si no, buscar contenedor Docker activo/detenido con imagen `*minecraft*` (ej. `itzg/minecraft-server`).
3. Si no, buscar servicio `systemd` (`--user` o sistema) o `server.properties` en el directorio actual.
4. Si se pasan `--rcon-host` / `--rcon-pass` → usar backend `remote`.

---

## 5. Configuración (`~/.config/craftop/config.toml`)

```toml
[general]
name = "Mi Servidor SMP"
refresh_ms = 2000
backend = "auto" # auto | docker | systemd | remote

[rcon]
host = "127.0.0.1"
port = 25575
password = "" # o leer automáticamente de server.properties / env RCON_PASSWORD

[docker]
container = "minecraft"

[systemd]
unit = "mc263"
user = true
server_dir = "/home/hans/Proyectos/open/mc-263/server"
backup_cmd = "/home/hans/Proyectos/open/mc-263/backup.sh"

[homelab]
lazymc_unit = "lazymc"
playit_unit = "mc263-playit"
tailscale_unit = "mc263-tailscale"
hwmon_sensors = true
```

---

## 6. Fases de Implementación

### Fase 1 — Core + RCON + TUI base
- [x] Estructura de módulos, `config.rs` y CLI con `clap`.
- [x] Cliente RCON async (`src/rcon.rs`) con:
  - reconexión automática,
  - `list` (jugadores online/máximo),
  - TPS dual (`/tps` en Paper/Spigot + delta `time query gametime` en Vanilla/Fabric).
- [x] Backend `remote` funcional de punta a punta.
- [x] Layout Ratatui inicial (Header, Rendimiento con sparklines, Jugadores, Consola/Prompt RCON).

### Fase 2 — Backends `systemd` y `docker`
- [x] Backend `systemd`: estado/uptime vía `systemctl`, CPU/RSS vía `/proc`, JVM Heap vía `jcmd`, lectura de `latest.log`, tamaño de mundo/regiones `.mca` y backups.
- [x] Backend `docker`: conexión a Docker socket (`bollard`), stats en tiempo real (CPU/RAM/Net IO), `docker logs`, `start/stop/restart`.
- [x] Autodetección de backend en `config.rs`.

### Fase 3 — Extras de Homelab y Pulido UX
- [x] Colector `homelab.rs`: `lazymc`, sensores `hwmon` (temperatura CPU + RPM fan sin nombres hardcodeados), túneles `playit.gg` y `Tailscale`, chequeo de puerto `25565`.
- [x] Atajos de teclado con confirmación doble (`s` start, `x` stop, `R` restart, `b` backup, `:` o `c` comando RCON, `/` filtrar logs, `q` salir).
- [x] Soporte para cambio de tamaño de terminal y degradación elegante en terminales pequeñas.
- [x] Descubrimiento universal de instancias (Docker, `systemd`, JVM local) + selector interactivo (`--list`, `--pick`).

### Fase 4 — Distribución y Release Open Source
- [x] Tests unitarios (parseo RCON, cálculo TPS, parseo `server.properties`, filtros de logs, descubrimiento de instancias, `systemctl`/`jcmd`/Docker stats).
- [x] GitHub Actions para CI y compilación de binarios estáticos (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`).
- [ ] GIF/asciinema demo para el `README.md` y publicación en crates.io.

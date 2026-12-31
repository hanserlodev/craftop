//! Async Source RCON client and universal TPS calculation (Paper `/tps` + Vanilla/Fabric `time query gametime`).

use anyhow::{Context, Result, anyhow, bail};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const PACKET_TYPE_RESPONSE: i32 = 0;
const PACKET_TYPE_EXEC: i32 = 2;
const PACKET_TYPE_AUTH_RESPONSE: i32 = 2;
const PACKET_TYPE_AUTH: i32 = 3;

const MAX_PACKET_SIZE: usize = 65_536;
const MAX_RESPONSE_PACKETS: usize = 64;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RconPacket {
    pub id: i32,
    pub packet_type: i32,
    pub body: String,
}

impl RconPacket {
    pub fn new(id: i32, packet_type: i32, body: impl Into<String>) -> Self {
        Self {
            id,
            packet_type,
            body: body.into(),
        }
    }

    /// Encode packet into Source RCON wire format (little-endian).
    pub fn encode(&self) -> Vec<u8> {
        let body_bytes = self.body.as_bytes();
        let size = (4 + 4 + body_bytes.len() + 2) as i32;
        let mut buf = Vec::with_capacity(4 + size as usize);
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(&self.id.to_le_bytes());
        buf.extend_from_slice(&self.packet_type.to_le_bytes());
        buf.extend_from_slice(body_bytes);
        buf.extend_from_slice(&[0u8, 0u8]);
        buf
    }

    /// Decode packet payload (excluding the leading 4-byte size prefix).
    pub fn decode_payload(payload: &[u8]) -> Result<Self> {
        if payload.len() < 10 {
            bail!("RCON packet too short: {} bytes", payload.len());
        }
        let id = i32::from_le_bytes(payload[0..4].try_into()?);
        let packet_type = i32::from_le_bytes(payload[4..8].try_into()?);
        // Strip the two trailing null bytes
        let body_end = payload.len().saturating_sub(2);
        let body = String::from_utf8_lossy(&payload[8..body_end])
            .trim_end_matches('\0')
            .to_string();

        Ok(Self {
            id,
            packet_type,
            body,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerList {
    pub online: u32,
    pub max: u32,
    pub players: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TpsSource {
    PaperTps,
    GameTimeDelta,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TpsReading {
    pub tps_1m: f64,
    pub tps_5m: Option<f64>,
    pub tps_15m: Option<f64>,
    pub source: TpsSource,
}

/// Tracks previous `time query gametime` sample to compute TPS on Vanilla/Fabric servers.
#[derive(Debug, Default)]
pub struct TpsTracker {
    paper_supported: Option<bool>,
    last_gametime: Option<(u64, Instant)>,
}

impl TpsTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a `gametime` sample and compute TPS delta if a previous sample exists.
    pub fn record_gametime(&mut self, ticks: u64, now: Instant) -> Option<TpsReading> {
        let reading = if let Some((prev_ticks, prev_time)) = self.last_gametime {
            let dt = now.duration_since(prev_time).as_secs_f64();
            if dt >= 0.25 && ticks >= prev_ticks {
                let raw_tps = (ticks - prev_ticks) as f64 / dt;
                Some(TpsReading {
                    tps_1m: raw_tps.clamp(0.0, 20.0),
                    tps_5m: None,
                    tps_15m: None,
                    source: TpsSource::GameTimeDelta,
                })
            } else {
                None
            }
        } else {
            None
        };

        self.last_gametime = Some((ticks, now));
        reading
    }

    pub fn reset(&mut self) {
        self.last_gametime = None;
        self.paper_supported = None;
    }

    /// Query TPS from RCON, preferring `/tps` (Paper/Spigot) and falling back to `time query gametime`.
    pub async fn query_tps(&mut self, client: &mut RconClient) -> Result<Option<TpsReading>> {
        if self.paper_supported != Some(false)
            && let Ok(resp) = client.send("tps").await
        {
            if let Some(reading) = parse_paper_tps(&resp) {
                self.paper_supported = Some(true);
                return Ok(Some(reading));
            }
            self.paper_supported = Some(false);
        }

        let resp = client.send("time query gametime").await?;
        if let Some(ticks) = parse_gametime(&resp) {
            return Ok(self.record_gametime(ticks, Instant::now()));
        }

        Ok(None)
    }
}

/// Async Source RCON client with automatic reconnection and timeouts.
pub struct RconClient {
    host: String,
    port: u16,
    password: String,
    timeout: Duration,
    stream: Option<TcpStream>,
    next_id: i32,
}

impl RconClient {
    pub fn new(host: impl Into<String>, port: u16, password: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            port,
            password: password.into(),
            timeout: DEFAULT_TIMEOUT,
            stream: None,
            next_id: 1,
        }
    }

    #[allow(dead_code)]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    #[allow(dead_code)]
    pub fn disconnect(&mut self) {
        self.stream = None;
    }

    fn alloc_id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id = if self.next_id >= i32::MAX - 1 {
            1
        } else {
            self.next_id + 1
        };
        id
    }

    pub async fn connect(&mut self) -> Result<()> {
        let addr = format!("{}:{}", self.host, self.port);
        let mut stream = timeout(self.timeout, TcpStream::connect(&addr))
            .await
            .with_context(|| format!("RCON connect timeout to {addr}"))?
            .with_context(|| format!("Failed to connect to RCON at {addr}"))?;

        let auth_id = self.alloc_id();
        let auth_pkt = RconPacket::new(auth_id, PACKET_TYPE_AUTH, &self.password);
        write_packet(&mut stream, &auth_pkt, self.timeout).await?;

        // Some servers send an empty RESPONSE_VALUE before AUTH_RESPONSE
        for _ in 0..2 {
            let resp = read_packet(&mut stream, self.timeout).await?;
            if resp.packet_type == PACKET_TYPE_AUTH_RESPONSE {
                if resp.id == -1 {
                    bail!("RCON authentication failed (invalid password)");
                }
                if resp.id != auth_id {
                    bail!("RCON authentication ID mismatch");
                }
                self.stream = Some(stream);
                return Ok(());
            }
            if resp.packet_type != PACKET_TYPE_RESPONSE {
                bail!(
                    "Unexpected RCON packet type during auth: {}",
                    resp.packet_type
                );
            }
        }

        bail!("Did not receive RCON auth response");
    }

    /// Execute an RCON command, automatically reconnecting once on connection drop.
    pub async fn send(&mut self, command: &str) -> Result<String> {
        if self.stream.is_none() {
            self.connect().await?;
        }

        match self.send_once(command).await {
            Ok(resp) => Ok(resp),
            Err(first_err) => {
                self.stream = None;
                if let Err(reconnect_err) = self.connect().await {
                    return Err(anyhow!("{first_err}; reconnect failed: {reconnect_err}"));
                }
                self.send_once(command).await
            }
        }
    }

    async fn send_once(&mut self, command: &str) -> Result<String> {
        let req_id = self.alloc_id();
        let sentinel_id = self.next_id;
        self.next_id = if self.next_id >= i32::MAX - 1 {
            1
        } else {
            self.next_id + 1
        };
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| anyhow!("RCON not connected"))?;

        let body = exchange(stream, req_id, sentinel_id, command, self.timeout).await?;
        Ok(strip_mc_colors(&body))
    }

    /// Query online players using the standard Minecraft `list` command.
    pub async fn query_players(&mut self) -> Result<PlayerList> {
        let resp = self.send("list").await?;
        parse_player_list(&resp).ok_or_else(|| anyhow!("Could not parse `list` response: {resp}"))
    }
}

async fn write_packet<S: AsyncWrite + Unpin>(
    stream: &mut S,
    pkt: &RconPacket,
    io_timeout: Duration,
) -> Result<()> {
    let encoded = pkt.encode();
    timeout(io_timeout, stream.write_all(&encoded))
        .await
        .context("RCON write timeout")?
        .context("RCON write failed")?;
    Ok(())
}

async fn read_packet<S: AsyncRead + Unpin>(
    stream: &mut S,
    io_timeout: Duration,
) -> Result<RconPacket> {
    let mut len_buf = [0u8; 4];
    timeout(io_timeout, stream.read_exact(&mut len_buf))
        .await
        .context("RCON read length timeout")?
        .context("RCON read length failed")?;

    let size = i32::from_le_bytes(len_buf);
    if size < 10 || (size as usize) > MAX_PACKET_SIZE {
        bail!("Invalid RCON packet size: {size}");
    }

    let mut payload = vec![0u8; size as usize];
    timeout(io_timeout, stream.read_exact(&mut payload))
        .await
        .context("RCON read payload timeout")?
        .context("RCON read payload failed")?;

    RconPacket::decode_payload(&payload)
}

/// Send `command` followed by an empty sentinel packet and collect every fragment of the
/// response (servers split bodies over 4096 bytes) until the sentinel is echoed back.
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    req_id: i32,
    sentinel_id: i32,
    command: &str,
    io_timeout: Duration,
) -> Result<String> {
    write_packet(
        stream,
        &RconPacket::new(req_id, PACKET_TYPE_EXEC, command),
        io_timeout,
    )
    .await?;
    write_packet(
        stream,
        &RconPacket::new(sentinel_id, PACKET_TYPE_RESPONSE, ""),
        io_timeout,
    )
    .await?;

    let mut body = String::new();
    for _ in 0..MAX_RESPONSE_PACKETS {
        let resp = read_packet(stream, io_timeout).await?;
        if resp.id == sentinel_id {
            return Ok(body);
        }
        if resp.id != req_id {
            bail!(
                "RCON response ID mismatch (expected {req_id}, got {})",
                resp.id
            );
        }
        body.push_str(&resp.body);
    }
    bail!("RCON response exceeded {MAX_RESPONSE_PACKETS} packets")
}

/// Remove Minecraft section-sign formatting codes (`§a`, `§l`, `§r`, etc.).
pub fn strip_mc_colors(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            let _ = chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// Parse standard Minecraft `list` output:
/// e.g. `There are 2 of a max of 20 players online: Steve, Alex`
/// or   `There are 0/20 players online:`
pub fn parse_player_list(raw: &str) -> Option<PlayerList> {
    let clean = strip_mc_colors(raw);
    let clean = clean.trim();

    let (header, names_part) = match clean.split_once(':') {
        Some((h, n)) => (h, n),
        None => (clean, ""),
    };

    let nums: Vec<u32> = header
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();

    if nums.len() < 2 {
        return None;
    }

    let players: Vec<String> = names_part
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();

    Some(PlayerList {
        online: nums[0],
        max: nums[1],
        players,
    })
}

/// Parse Paper/Purpur/Spigot `/tps` output:
/// e.g. `TPS from last 1m, 5m, 15m: *20.0, 19.98, 19.95`
pub fn parse_paper_tps(raw: &str) -> Option<TpsReading> {
    let clean = strip_mc_colors(raw);
    if !clean.to_ascii_lowercase().contains("tps") {
        return None;
    }

    let values_part = clean.split_once(':')?.1;
    let vals: Vec<f64> = values_part
        .split(',')
        .filter_map(|token| {
            let trimmed = token.trim().trim_start_matches('*');
            trimmed.parse::<f64>().ok()
        })
        .collect();

    let tps_1m = *vals.first()?;
    Some(TpsReading {
        tps_1m: tps_1m.clamp(0.0, 20.0),
        tps_5m: vals.get(1).copied().map(|v| v.clamp(0.0, 20.0)),
        tps_15m: vals.get(2).copied().map(|v| v.clamp(0.0, 20.0)),
        source: TpsSource::PaperTps,
    })
}

/// Parse `time query gametime` output:
/// e.g. `The time is 123456`
pub fn parse_gametime(raw: &str) -> Option<u64> {
    let clean = strip_mc_colors(raw);
    clean
        .split(|c: char| !c.is_ascii_digit())
        .rfind(|s| !s.is_empty())
        .and_then(|s| s.parse::<u64>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_roundtrip() {
        let pkt = RconPacket::new(42, PACKET_TYPE_EXEC, "list");
        let bytes = pkt.encode();
        let size = i32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
        assert_eq!(size, bytes.len() - 4);
        let decoded = RconPacket::decode_payload(&bytes[4..]).unwrap();
        assert_eq!(decoded, pkt);
    }

    #[test]
    fn strips_mc_color_codes() {
        assert_eq!(
            strip_mc_colors("§6TPS from last 1m, 5m, 15m: §a*20.0, §a19.95, §e18.5"),
            "TPS from last 1m, 5m, 15m: *20.0, 19.95, 18.5"
        );
    }

    #[test]
    fn parses_player_list_vanilla() {
        let parsed =
            parse_player_list("There are 2 of a max of 20 players online: Steve, Alex").unwrap();
        assert_eq!(parsed.online, 2);
        assert_eq!(parsed.max, 20);
        assert_eq!(parsed.players, vec!["Steve", "Alex"]);
    }

    #[test]
    fn parses_player_list_empty() {
        let parsed = parse_player_list("There are 0 of a max of 10 players online:").unwrap();
        assert_eq!(parsed.online, 0);
        assert_eq!(parsed.max, 10);
        assert!(parsed.players.is_empty());
    }

    #[test]
    fn parses_paper_tps() {
        let reading =
            parse_paper_tps("§6TPS from last 1m, 5m, 15m: §a*20.0, §a19.98, §a19.95").unwrap();
        assert_eq!(reading.source, TpsSource::PaperTps);
        assert!((reading.tps_1m - 20.0).abs() < 1e-6);
        assert!((reading.tps_5m.unwrap() - 19.98).abs() < 1e-6);
        assert!((reading.tps_15m.unwrap() - 19.95).abs() < 1e-6);
    }

    #[test]
    fn ignores_unknown_tps_command() {
        assert!(parse_paper_tps("Unknown or incomplete command, see below for error").is_none());
    }

    #[test]
    fn parses_gametime_and_computes_delta_tps() {
        assert_eq!(parse_gametime("The time is 48200"), Some(48200));

        let mut tracker = TpsTracker::new();
        let t0 = Instant::now();
        assert!(tracker.record_gametime(1000, t0).is_none());

        let t1 = t0 + Duration::from_secs(2);
        let reading = tracker.record_gametime(1030, t1).unwrap();
        assert_eq!(reading.source, TpsSource::GameTimeDelta);
        assert!((reading.tps_1m - 15.0).abs() < 1e-6);

        let t2 = t1 + Duration::from_secs(2);
        let clamped = tracker.record_gametime(1080, t2).unwrap();
        assert!((clamped.tps_1m - 20.0).abs() < 1e-6);
    }

    #[tokio::test]
    async fn collects_multi_packet_response_until_sentinel() {
        let (mut client, mut server) = tokio::io::duplex(64 * 1024);
        let srv = tokio::spawn(async move {
            let cmd = read_packet(&mut server, Duration::from_secs(1))
                .await
                .unwrap();
            let sentinel = read_packet(&mut server, Duration::from_secs(1))
                .await
                .unwrap();
            for part in ["hello ", "big ", "world"] {
                let p = RconPacket::new(cmd.id, PACKET_TYPE_RESPONSE, part);
                server.write_all(&p.encode()).await.unwrap();
            }
            let p = RconPacket::new(sentinel.id, PACKET_TYPE_RESPONSE, "");
            server.write_all(&p.encode()).await.unwrap();
        });
        let out = exchange(&mut client, 7, 8, "help", Duration::from_secs(1))
            .await
            .unwrap();
        srv.await.unwrap();
        assert_eq!(out, "hello big world");
    }
}

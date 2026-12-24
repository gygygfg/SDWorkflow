//! 公网 P2P：iroh QUIC（优先直连打洞，打不通走自建 relay）。
//!
//! 拓扑：
//! ```text
//! 手机 ──iroh（UDP 直连，失败自动走 relay）──► sdwd
//!                                               └─ 内层就是普通 HTTP（QUIC 已加密/认证）
//!                                                  → 公网边界路由（127.0.0.1:18466）
//! ```
//!
//! 和 frp 中转的关系：
//! - P2P 是**首选**：能直连就直连，实在打不通 iroh 自己落 relay；
//! - 手机连不上 P2P（老版本/relay 不可达）时，退回 `relay.rs` 的 nginx+frp 中转；
//! - 两条路最终都进同一个公网边界路由，权限模型完全一样（设备 token + 管理接口 403）。
//!
//! 为什么不再套一层 TLS：iroh 的外层 QUIC 已经是端到端加密，并且双方
//! EndpointId 互相认证；再套 TLS 只会让手机必须装本地 CA。P2P 只用于已配对设备，
//! 未配对的对端只能拿到公网边界路由的 401/配对限流。
//!
//! 配置：
//! - `SDW_P2P=0`：关闭 P2P；
//! - `SDW_P2P_RELAY`：自建 relay 地址（来自 `.env`；不设置则不走 relay），
//!   逗号分隔可给多个，`off` 表示只打洞不中继；
//! - `SDW_P2P_COORD`：协调服务地址（来自 `.env` / 环境变量）；
//! - `SDW_P2P_KEY`：显式指定身份文件（测试用）。

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use iroh::endpoint::{presets, Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, RelayConfig, RelayMap, RelayMode, SecretKey};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

use crate::state::AppState;

/// 手机和电脑之间的 ALPN。
pub const ALPN: &[u8] = b"sdw/tcp/1";

#[derive(Default)]
pub struct P2pRuntime {
    endpoint: tokio::sync::Mutex<Option<Endpoint>>,
    ticket: RwLock<Option<EndpointAddr>>,
    error: Mutex<String>,
    started_at: RwLock<Option<Instant>>,
    enabled: AtomicBool,
}

impl std::fmt::Debug for P2pRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("P2pRuntime").finish_non_exhaustive()
    }
}

impl P2pRuntime {
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> String {
        self.error.lock().map(|v| v.clone()).unwrap_or_default()
    }

    fn set_error(&self, msg: impl Into<String>) {
        *self.error.lock().unwrap_or_else(|e| e.into_inner()) = msg.into();
    }

    pub fn ticket(&self) -> Option<EndpointAddr> {
        self.ticket.read().ok().and_then(|v| v.clone())
    }

    pub fn uptime_secs(&self) -> Option<u64> {
        self.started_at
            .read()
            .ok()
            .and_then(|v| *v)
            .map(|t| t.elapsed().as_secs())
    }
}

// ---------------------------------------------------------------- 配置/身份

fn relay_urls() -> Vec<String> {
    let raw = std::env::var("SDW_P2P_RELAY").unwrap_or_default();
    if raw.trim().eq_ignore_ascii_case("off") {
        return Vec::new();
    }
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.ends_with('/') {
                s.to_string()
            } else {
                format!("{s}/")
            }
        })
        .collect()
}

fn relay_map() -> Result<RelayMap, String> {
    let map = RelayMap::empty();
    for raw in relay_urls() {
        let url: iroh::RelayUrl = raw
            .parse()
            .map_err(|e| format!("自建 relay 地址不合法（{raw}）：{e}"))?;
        map.insert(url.clone(), Arc::new(RelayConfig::new(url, None)));
    }
    Ok(map)
}

pub fn key_path(_home: &Path) -> PathBuf {
    if let Some(path) = std::env::var_os("SDW_P2P_KEY") {
        return PathBuf::from(path);
    }
    // 跟 machine.id 一样放在用户配置目录：换 SDW_HOME 不换 EndpointId。
    crate::relay::stable_dir().join("machine.p2p.key")
}

fn load_or_create_key(path: &Path) -> anyhow::Result<SecretKey> {
    if let Ok(text) = std::fs::read_to_string(path) {
        let raw = text.trim();
        if raw.len() == 64 {
            let mut bytes = [0u8; 32];
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&raw[i * 2..i * 2 + 2], 16)
                    .map_err(|e| anyhow::anyhow!("解析 P2P 私钥失败：{e}"))?;
            }
            return Ok(SecretKey::from_bytes(&bytes));
        }
    }
    let secret = SecretKey::generate();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let hex: String = secret
        .to_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(path, format!("{hex}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(secret)
}

/// 协调服务地址（发布配对码 → 手机按码取 ticket）。
pub fn coord_url(state: &AppState) -> Option<String> {
    if let Ok(url) = std::env::var("SDW_P2P_COORD") {
        let url = url.trim().trim_end_matches('/').to_string();
        if !url.is_empty() {
            return Some(url);
        }
    }
    crate::relay::enroll_config(&state.home)
        .and_then(|cfg| cfg.coord_url)
        .map(|url| url.trim().trim_end_matches('/').to_string())
        .filter(|url| !url.is_empty())
}

// ---------------------------------------------------------------- 启动

pub async fn startup(state: Arc<AppState>) {
    if std::env::var("SDW_P2P")
        .map(|v| v.trim() == "0")
        .unwrap_or(false)
    {
        state.p2p.set_error("已关闭（SDW_P2P=0）");
        return;
    }
    if let Err(error) = start(state.clone()).await {
        state.p2p.set_error(error.to_string());
        crate::logging::log(
            crate::logging::Level::Warn,
            "p2p_start_failed",
            json!({"error": error.to_string()}),
        );
    }
}

async fn start(state: Arc<AppState>) -> anyhow::Result<()> {
    let key = load_or_create_key(&key_path(&state.home))?;
    let map = relay_map().map_err(anyhow::Error::msg)?;
    let has_relay = !map.is_empty();
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .alpns(vec![ALPN.to_vec()]);
    if has_relay {
        builder = builder.relay_mode(RelayMode::Custom(map));
    }
    let endpoint = builder.bind().await?;

    // 拿到第一个可用地址（relay 或直连）再对外公布，避免手机拿到空 ticket。
    let online = tokio::time::timeout(Duration::from_secs(15), endpoint.online()).await;
    if online.is_err() && !has_relay {
        state.p2p.set_error("P2P 端点 15 秒内没拿到可用地址");
    }
    let ticket = tidy_ticket(endpoint.addr());
    if ticket.addrs.is_empty() {
        state
            .p2p
            .set_error("P2P 端点没有可用地址（relay 和直连都没连上）");
    }
    if let Ok(mut guard) = state.p2p.ticket.write() {
        *guard = Some(ticket.clone());
    }
    if let Ok(mut guard) = state.p2p.started_at.write() {
        *guard = Some(Instant::now());
    }
    state.p2p.enabled.store(true, Ordering::Relaxed);
    state.p2p.set_error("");
    *state.p2p.endpoint.lock().await = Some(endpoint.clone());
    crate::logging::log(
        crate::logging::Level::Info,
        "p2p_started",
        json!({
            "endpoint_id": endpoint.id().to_string(),
            "relay": relay_urls(),
            "addrs": ticket.addrs.len(),
        }),
    );

    let edge = std::env::var("SDW_P2P_EDGE").unwrap_or_else(|_| crate::relay::edge_addr(&state));
    tokio::spawn(accept_loop(state.clone(), endpoint, edge));
    Ok(())
}

async fn accept_loop(_state: Arc<AppState>, endpoint: Endpoint, edge: String) {
    while let Some(incoming) = endpoint.accept().await {
        let edge = edge.clone();
        tokio::spawn(async move {
            let conn = match incoming.await {
                Ok(conn) => conn,
                Err(error) => {
                    crate::logging::log(
                        crate::logging::Level::Debug,
                        "p2p_connect_failed",
                        json!({"error": error.to_string()}),
                    );
                    return;
                }
            };
            let peer = conn.remote_id().to_string();
            crate::logging::log(
                crate::logging::Level::Info,
                "p2p_connected",
                json!({"peer": peer}),
            );
            serve_connection(conn, edge, peer).await;
        });
    }
}

/// 一条 P2P 连接上可以开多条 bi-stream（手机每个 TCP 连接一条）。
async fn serve_connection(conn: Connection, edge: String, peer: String) {
    loop {
        let (send, recv) = match conn.accept_bi().await {
            Ok(pair) => pair,
            Err(_) => return,
        };
        let edge = edge.clone();
        let peer = peer.clone();
        tokio::spawn(async move {
            eprintln!("p2p stream accepted from {peer}");
            let mut tcp = match TcpStream::connect(&edge).await {
                Ok(tcp) => tcp,
                Err(error) => {
                    crate::logging::log(
                        crate::logging::Level::Warn,
                        "p2p_edge_unreachable",
                        json!({"edge": edge, "error": error.to_string()}),
                    );
                    return;
                }
            };
            eprintln!("p2p edge connected {edge}");
            let mut stream = BiStream { send, recv };
            let copied = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
            eprintln!("p2p copy done: {copied:?}");
            if let Err(error) = copied {
                crate::logging::log(
                    crate::logging::Level::Debug,
                    "p2p_stream_ended",
                    json!({"peer": peer, "error": error.to_string()}),
                );
            }
        });
    }
}

/// ticket 里只留手机可能连得上的地址：relay + 主网卡私有地址 + Tailscale。
/// Docker/VM 网桥（172.16/12 里一堆）和公网 IPv6 对手机没用，还会拖慢打洞。
fn tidy_ticket(mut ticket: EndpointAddr) -> EndpointAddr {
    let primary = crate::tls::lan_ipv4();
    ticket
        .addrs
        .retain(|addr| keep_ticket_addr(addr, primary.as_deref()));
    ticket
}

fn keep_ticket_addr(addr: &iroh::TransportAddr, primary: Option<&str>) -> bool {
    match addr {
        iroh::TransportAddr::Relay(_) => true,
        iroh::TransportAddr::Ip(ip) => {
            let text = ip.ip().to_string();
            text.starts_with("100.") || primary == Some(text.as_str())
        }
        _ => false,
    }
}

/// iroh 的 send/recv 两半合成一个 `AsyncRead + AsyncWrite`，给 `copy_bidirectional` 用。
struct BiStream {
    send: SendStream,
    recv: RecvStream,
}

impl AsyncRead for BiStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        tokio::io::AsyncRead::poll_read(Pin::new(&mut self.recv), cx, buf)
    }
}

impl AsyncWrite for BiStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        tokio::io::AsyncWrite::poll_write(Pin::new(&mut self.send), cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        tokio::io::AsyncWrite::poll_flush(Pin::new(&mut self.send), cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        tokio::io::AsyncWrite::poll_shutdown(Pin::new(&mut self.send), cx)
    }
}

// ---------------------------------------------------------------- 协调服务

/// 生成配对码后把 ticket 发布到协调服务，手机凭码换取 ticket。
///
/// 只发布最小信息：码（不落明文，服务端自己算哈希）、ticket、过期时间。
/// 失败不影响配对码本身（局域网/中转仍然可用）。
pub async fn publish_pairing_code(state: &AppState, code: &str, expires_at: i64) {
    let Some(coord) = coord_url(state) else {
        return;
    };
    let Some(ticket) = state.p2p.ticket() else {
        return;
    };
    let Some(token) = coord_announce_token(state) else {
        crate::logging::log(
            crate::logging::Level::Warn,
            "p2p_coord_token_missing",
            json!({"error": "协调服务发布需要 SDW_RELAY_ENROLL_TOKEN 或 SDW_P2P_ANNOUNCE_TOKEN"}),
        );
        return;
    };
    let Ok(ticket) = serde_json::to_value(&ticket) else {
        return;
    };
    let public = {
        let cfg = state
            .relay
            .cfg
            .read()
            .map(|v| v.clone())
            .unwrap_or_default();
        crate::relay::public_url(&cfg)
    };
    let body = json!({
        "code": code,
        "ticket": ticket,
        "public_url": public,
        "expires_at": expires_at,
    });
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(_) => return,
    };
    match client
        .post(format!("{coord}/announce"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            crate::logging::log(
                crate::logging::Level::Info,
                "p2p_coord_published",
                json!({}),
            );
        }
        Ok(resp) => {
            crate::logging::log(
                crate::logging::Level::Warn,
                "p2p_coord_publish_failed",
                json!({"status": resp.status().as_u16()}),
            );
        }
        Err(error) => {
            crate::logging::log(
                crate::logging::Level::Warn,
                "p2p_coord_unreachable",
                json!({"error": error.to_string()}),
            );
        }
    }
}

fn coord_announce_token(state: &AppState) -> Option<String> {
    if let Ok(token) = std::env::var("SDW_P2P_ANNOUNCE_TOKEN") {
        let token = token.trim().to_string();
        if !token.is_empty() {
            return Some(token);
        }
    }
    crate::relay::enroll_config(&state.home)
        .map(|config| config.token.trim().to_string())
        .filter(|token| !token.is_empty())
}

// ---------------------------------------------------------------- 状态

pub fn status(state: &AppState) -> sdw_contract::dto::P2pStatusResponse {
    let ticket = state.p2p.ticket();
    sdw_contract::dto::P2pStatusResponse {
        enabled: state.p2p.enabled(),
        reason: if state.p2p.enabled() {
            String::new()
        } else {
            let error = state.p2p.error();
            if error.is_empty() {
                "未启动（等待网络/relay）".to_string()
            } else {
                error
            }
        },
        endpoint_id: ticket.as_ref().map(|t| t.id.to_string()),
        relay: ticket.as_ref().and_then(|t| {
            t.addrs.iter().find_map(|addr| match addr {
                iroh::TransportAddr::Relay(url) => Some(url.to_string()),
                _ => None,
            })
        }),
        addrs: ticket
            .as_ref()
            .map(|t| t.addrs.iter().map(|a| a.to_string()).collect())
            .unwrap_or_default(),
    }
}

pub fn info(state: &AppState) -> Option<sdw_contract::dto::P2pInfoResponse> {
    let ticket = state.p2p.ticket()?;
    Some(sdw_contract::dto::P2pInfoResponse {
        enabled: state.p2p.enabled(),
        endpoint_id: ticket.id.to_string(),
        relay: ticket.addrs.iter().find_map(|addr| match addr {
            iroh::TransportAddr::Relay(url) => Some(url.to_string()),
            _ => None,
        }),
        ticket: serde_json::to_value(&ticket).unwrap_or(serde_json::Value::Null),
        uptime_secs: state.p2p.uptime_secs(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_urls_require_env_and_honor_off() {
        std::env::remove_var("SDW_P2P_RELAY");
        assert!(relay_urls().is_empty());
        std::env::set_var("SDW_P2P_RELAY", "https://relay.example.com");
        assert_eq!(relay_urls(), vec!["https://relay.example.com/".to_string()]);
        std::env::set_var("SDW_P2P_RELAY", "off");
        assert!(relay_urls().is_empty());
        std::env::set_var("SDW_P2P_RELAY", "https://a.example,https://b.example/");
        assert_eq!(
            relay_urls(),
            vec![
                "https://a.example/".to_string(),
                "https://b.example/".to_string()
            ]
        );
        std::env::remove_var("SDW_P2P_RELAY");
    }

    #[test]
    fn ticket_keeps_only_reachable_addrs() {
        use iroh::TransportAddr;
        let relay = TransportAddr::Relay("https://relay.example/".parse().unwrap());
        let primary = TransportAddr::Ip("192.168.1.10:1000".parse().unwrap());
        let docker = TransportAddr::Ip("172.17.0.1:1000".parse().unwrap());
        let tailscale = TransportAddr::Ip("100.64.1.2:1000".parse().unwrap());
        let public = TransportAddr::Ip("203.0.113.5:1000".parse().unwrap());
        assert!(keep_ticket_addr(&relay, Some("192.168.1.10")));
        assert!(keep_ticket_addr(&primary, Some("192.168.1.10")));
        assert!(keep_ticket_addr(&tailscale, Some("192.168.1.10")));
        assert!(!keep_ticket_addr(&docker, Some("192.168.1.10")));
        assert!(!keep_ticket_addr(&public, Some("192.168.1.10")));
    }

    #[test]
    fn key_file_round_trips_and_is_stable() {
        let dir = std::env::temp_dir().join(format!("sdw-p2p-key-{}", uuid::Uuid::new_v4()));
        let path = dir.join("machine.p2p.key");
        let first = load_or_create_key(&path).unwrap();
        let second = load_or_create_key(&path).unwrap();
        assert_eq!(first.public(), second.public());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.trim().len(), 64);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_dir_all(dir).ok();
    }
}

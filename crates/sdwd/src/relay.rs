//! 公网中转：自建跳板机（nginx + frp）+ 自动申请链路。
//!
//! 拓扑（nginx 终止 TLS，手机 WebView 不需要装 CA）：
//! ```text
//! 手机 https://<随机>.sdw.example.com/ui/
//!   │ TLS（跳板机上的 Let's Encrypt 证书）
//!   ▼
//! 跳板机 :443 sdw-relay 按 SNI 分流 → 127.0.0.1:4453（nginx）
//!   │ nginx 按 Host 选上游 → 127.0.0.1:556x（frps 给这条链路开的远端端口）
//!   ▼
//! frps ◀── frp 加密隧道 ── frpc（Windows 随包，构建时 Authenticode 签名）──► 127.0.0.1:18466（sdwd 公网监听）
//! ```
//!
//! 规矩：
//! - 公网监听**只绑回环**（默认 `127.0.0.1:18466`），只有 frpc 能喂进来；
//!   打到它上面的请求一律按公网处理，**不看来源 IP**（frpc 从 127.0.0.1 进来）；
//! - 设备管理、配对码生成、花费确认、诊断、中转状态在公网入口一律 403；
//! - 已配对手机可读取并触发更新（明确选择更新桌面端或移动端），仍然要求设备 token；
//! - 已安装的 exe 自动向跳板机申请链路（`.env` 的 `SDW_RELAY_ENROLL_*`），
//!   同一台机器重复申请是幂等的；
//! - 自检真的走一遍 `https://<链路域名>/api/v1/relay/echo`，证明
//!   relay → nginx → frps → frpc → 本机 整条链通；proof 由本机密钥签名，
//!   别的机器抢到同一条链路也伪造不出来。
//!
//! 注意：公网入口的 TLS 在跳板机 nginx 终止（手机只认公开 CA），所以跳板机
//! 能看到设备 token 级别的明文。设备 token 是设备粒度的，不是桌面管理 token；
//! 管理接口在公网入口被硬拒绝。端到端 TLS（本地 CA pin）留给 iroh 那条路。

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::state::AppState;

const DEFAULT_LISTEN: &str = "127.0.0.1:18466";
const DEFAULT_FRP_PORT: u16 = 443;
const PROBE_INTERVAL: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(12);
const ECHO_PROOF_HEADER: &str = "x-sdw-relay-proof";
const PAIR_WINDOW: Duration = Duration::from_secs(60);
const PAIR_MAX: usize = 20;
const MISSING_FRPC_NOTE: &str =
    "没找到 frpc（Windows 安装包会放在 exe 同目录；也可用 SDW_FRPC 指定路径）";

/// 请求来自公网入口（frp 隧道）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelayEdge;

pub fn is_relay(req: &Request) -> bool {
    req.extensions().get::<RelayEdge>().is_some()
}

/// 公网入口永远不可用的接口：设备管理、配对码生成、花费确认、诊断。
fn denied_on_edge(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/devices"
            | "/api/v1/devices/pairing-codes"
            | "/api/v1/relay/status"
            | "/api/v1/logs/upload"
            | "/api/v1/cost/pending"
    ) || path == "/api/v1/diagnostics"
        || path.starts_with("/api/v1/diagnostics/")
        || (path.starts_with("/api/v1/devices/") && path.ends_with("/revoke"))
        || (path.starts_with("/api/v1/cost/") && path.ends_with("/decision"))
        || (path.starts_with("/api/v1/platforms/") && path.contains("/login"))
}

/// 给公网监听加的中间件：打标记 + 硬拒绝本机专用接口 + 配对码限流。
pub async fn edge(State(state): State<Arc<AppState>>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    if denied_on_edge(&path) {
        return forbidden("该接口只在桌面本机可用");
    }
    if path == "/api/v1/relay/echo" && !verify_echo_request(&state, &req) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": { "code": "unauthorized", "message": "缺少或无效的中转自检凭据" }
            })),
        )
            .into_response();
    }
    if path == "/api/v1/devices/pair" && !state.relay.allow_pair() {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": { "code": "rate_limited", "message": "配对请求太频繁，稍后再试" }
            })),
        )
            .into_response();
    }
    req.extensions_mut().insert(RelayEdge);
    next.run(req).await
}

fn forbidden(message: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": { "code": "relay_forbidden", "message": message }
        })),
    )
        .into_response()
}

// ---------------------------------------------------------------- 配置

fn default_listen() -> String {
    DEFAULT_LISTEN.into()
}

fn default_frp_port() -> u16 {
    DEFAULT_FRP_PORT
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FrpConfig {
    #[serde(default)]
    pub server: String,
    #[serde(default = "default_frp_port")]
    pub port: u16,
    /// 隧道控制口的 SNI（随机串，不做 DNS 解析）
    #[serde(default)]
    pub sni: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub remote_port: u16,
    /// frps 自签证书（PEM），frpc 用它 pin 隧道
    #[serde(default)]
    pub ca_pem: String,
}

/// 跳板机 `POST /sdw-link/new` 返回的链路包，原样落盘成 `relay.json`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayConfig {
    #[serde(default)]
    pub enabled: bool,
    /// 公网域名：`k3f9x2m8q1.sdw.example.com`
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub link_id: String,
    #[serde(default = "default_listen")]
    pub listen: String,
    #[serde(default)]
    pub frp: FrpConfig,
    /// 自检 proof 的密钥；只在本机 relay.json 里，公网看不到。
    #[serde(default)]
    pub probe_secret: String,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            link_id: String::new(),
            listen: default_listen(),
            frp: FrpConfig::default(),
            probe_secret: String::new(),
        }
    }
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join("relay.json")
}

fn normalize_host(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(&s)
        .trim_end_matches('/')
        .to_string();
    if s.is_empty() || s.contains('/') || s.contains(':') {
        return None;
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    Some(s)
}

fn normalize_link(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty()
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(s)
}

fn validate(mut cfg: RelayConfig) -> Result<RelayConfig, String> {
    if !cfg.enabled {
        return Ok(cfg);
    }
    cfg.host = normalize_host(&cfg.host).ok_or("中转域名不合法（只写主机名，不带协议/端口）")?;
    cfg.link_id = normalize_link(&cfg.link_id).ok_or("链路 ID 不合法")?;
    if cfg.frp.server.trim().is_empty() {
        return Err("缺少 frp 服务器地址".into());
    }
    if cfg.frp.remote_port == 0 {
        return Err("缺少 frp 远端端口".into());
    }
    // 只允许绑回环：这条路只能由 frpc 喂进来
    let addr: SocketAddr = cfg
        .listen
        .trim()
        .parse()
        .map_err(|_| "中转监听地址不合法（形如 127.0.0.1:18466）")?;
    if !addr.ip().is_loopback() {
        return Err("中转监听必须绑 127.0.0.1".into());
    }
    Ok(cfg)
}

pub fn load(home: &Path) -> RelayConfig {
    std::fs::read_to_string(config_path(home))
        .ok()
        .and_then(|s| serde_json::from_str::<RelayConfig>(&s).ok())
        .unwrap_or_default()
}

fn save_to_disk(home: &Path, cfg: &RelayConfig) -> anyhow::Result<()> {
    let path = config_path(home);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, serde_json::to_vec_pretty(cfg)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // 里面有 frp token + 自检密钥，别让同机其它用户读到
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn public_url(cfg: &RelayConfig) -> String {
    if cfg.enabled && !cfg.host.trim().is_empty() {
        format!("https://{}/", cfg.host.trim())
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------- 自动申请

/// 安装包 `.env` / 环境变量里的 enrollment 配置（token 不进仓库）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnrollConfig {
    /// 形如 `https://example.com/sdw-link`
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub note: String,
    /// P2P 协调服务（发布配对码 → 手机按码取 ticket）。
    #[serde(default)]
    pub coord_url: Option<String>,
}

impl EnrollConfig {
    fn is_usable(&self) -> bool {
        !self.url.trim().is_empty() && !self.token.trim().is_empty()
    }
}

/// 读取顺序：环境变量（含 exe 同目录 `.env`）→ 兼容旧版 `config/relay_enroll.json` → `SDW_HOME/relay_enroll.json`。
pub fn enroll_config(home: &Path) -> Option<EnrollConfig> {
    let mut out = EnrollConfig::default();
    let mut hit = false;
    if let Ok(url) = std::env::var("SDW_RELAY_ENROLL_URL") {
        if !url.trim().is_empty() {
            out.url = url;
            hit = true;
        }
    }
    if let Ok(token) = std::env::var("SDW_RELAY_ENROLL_TOKEN") {
        if !token.trim().is_empty() {
            out.token = token;
            hit = true;
        }
    }
    if let Ok(note) = std::env::var("SDW_RELAY_ENROLL_NOTE") {
        out.note = note;
    }
    if !hit {
        let mut paths = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                paths.push(dir.join("config").join("relay_enroll.json"));
            }
        }
        paths.push(home.join("relay_enroll.json"));
        for p in paths {
            if let Some(cfg) = std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| serde_json::from_str::<EnrollConfig>(&t).ok())
            {
                if cfg.is_usable() {
                    out.url = cfg.url;
                    out.token = cfg.token;
                    if out.note.trim().is_empty() {
                        out.note = cfg.note;
                    }
                    out.coord_url = cfg.coord_url;
                    hit = true;
                    break;
                }
            }
        }
    }
    (hit && out.is_usable()).then_some(out)
}

fn valid_machine_id(s: &str) -> bool {
    let s = s.trim();
    (6..=64).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 稳定的机器身份目录（与 SDW_HOME 解耦：换库/覆盖安装不换链路）。
pub fn stable_dir() -> PathBuf {
    stable_config_dir()
}

fn stable_config_dir() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join("AppData").join("Roaming"));
        return base.join("SDWorkflow");
    }
    if let Some(base) = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return base.join("SDWorkflow");
    }
    home_dir().join(".config").join("SDWorkflow")
}

fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn read_id(path: &Path) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?.trim().to_string();
    valid_machine_id(&s).then_some(s)
}

fn write_id(path: &Path, id: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(path, id).is_err() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
}

fn new_machine_id() -> String {
    format!("pc-{}", &uuid::Uuid::new_v4().simple().to_string()[..16])
}

static MACHINE_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// 安装实例 ID：跳板机靠它做幂等（同一台机器重复申请不会占新端口）。
///
/// 读取顺序：`SDW_MACHINE_ID` → `SDW_HOME/machine.id` → 用户配置目录里的稳定身份
/// → 新生成一份，两处都写。
pub fn machine_id(home: &Path) -> String {
    MACHINE_ID.get_or_init(|| compute_machine_id(home)).clone()
}

fn compute_machine_id(home: &Path) -> String {
    if let Some(id) = std::env::var("SDW_MACHINE_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| valid_machine_id(v))
    {
        return id;
    }
    let local = home.join("machine.id");
    if let Some(id) = read_id(&local) {
        let stable = stable_config_dir().join("machine.id");
        if read_id(&stable).is_none() {
            write_id(&stable, &id);
        }
        return id;
    }
    let stable = stable_config_dir().join("machine.id");
    if let Some(id) = read_id(&stable) {
        write_id(&local, &id);
        return id;
    }
    let id = new_machine_id();
    write_id(&stable, &id);
    write_id(&local, &id);
    id
}

fn new_secret() -> String {
    let mut out = String::with_capacity(64);
    for _ in 0..2 {
        out.push_str(&uuid::Uuid::new_v4().simple().to_string());
    }
    out
}

async fn request_link(cfg: &EnrollConfig, machine: &str) -> Result<RelayConfig, String> {
    let url = format!("{}/new", cfg.url.trim_end_matches('/'));
    let body = json!({
        "machine_id": machine,
        "note": if cfg.note.trim().is_empty() { crate::tls::hostname() } else { cfg.note.trim().to_string() },
        "version": crate::bootstrap::VERSION,
        // 让跳板机用 nginx 终止 TLS（手机只认公开 CA）；老 v1 客户端不带这个字段。
        "mode": "nginx",
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(40))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败：{e}"))?;
    let resp = client
        .post(&url)
        .bearer_auth(cfg.token.trim())
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("连不上跳板机 {url}：{e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let msg = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| {
                v.get("message")
                    .and_then(|m| m.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| text.chars().take(200).collect());
        return Err(match status.as_u16() {
            401 | 403 => format!(
                "申请被拒绝（HTTP {}）：{}。安装包的 enrollment token 不对或已轮换",
                status.as_u16(),
                msg
            ),
            429 => format!("跳板机忙：{msg}"),
            _ => format!("申请链路失败（HTTP {}）：{}", status.as_u16(), msg),
        });
    }
    let parsed: RelayConfig =
        serde_json::from_str(&text).map_err(|e| format!("链路包不是合法 JSON：{e}"))?;
    validate(parsed).map_err(|e| format!("跳板机返回的链路包不合法：{e}"))
}

/// 真正去申请一次：写 relay.json → 起监听/frpc。成功返回最终配置。
pub async fn enroll_now(state: &Arc<AppState>) -> Result<RelayConfig, String> {
    let Some(enroll) = enroll_config(&state.home) else {
        return Err(
            "没有 enrollment 配置（缺少 SDW_RELAY_ENROLL_URL / SDW_RELAY_ENROLL_TOKEN）".into(),
        );
    };
    let previous_error = state.relay.enroll_error_text();
    state.relay.mark_enroll_attempt();
    let machine = machine_id(&state.home);
    if previous_error.is_empty() {
        crate::logging::log(
            crate::logging::Level::Info,
            "relay_enroll",
            json!({"url": enroll.url, "machine": machine}),
        );
    }
    match request_link(&enroll, &machine).await {
        Ok(mut cfg) => {
            if cfg.probe_secret.trim().is_empty() {
                cfg.probe_secret = new_secret();
            }
            if let Err(e) = save_to_disk(&state.home, &cfg) {
                return Err(format!("保存 relay.json 失败：{e}"));
            }
            if let Err(e) = apply(state).await {
                return Err(format!("链路已申请，但启动中转失败：{e}"));
            }
            state.relay.set_enroll_error("");
            crate::logging::log(
                crate::logging::Level::Info,
                "relay_enrolled",
                json!({"host": cfg.host, "link": cfg.link_id}),
            );
            Ok(cfg)
        }
        Err(e) => {
            // 4xx 是配置/凭证问题，重试没用；网络问题继续等
            if e.contains("HTTP 401") || e.contains("HTTP 403") {
                state.relay.enroll_permanent.store(true, Ordering::Relaxed);
            }
            state.relay.set_enroll_error(e.clone());
            if previous_error != e {
                crate::logging::log(
                    crate::logging::Level::Warn,
                    "relay_enroll_failed",
                    json!({"error": e}),
                );
            }
            Err(e)
        }
    }
}

const ENROLL_RETRY_CAP: Duration = Duration::from_secs(30 * 60);

fn enroll_retry_delay(failures: u32, error: &str) -> Duration {
    let base = if error.contains("连不上") { 180 } else { 60 };
    let exponent = failures.saturating_sub(1).min(5);
    Duration::from_secs((base * (1u64 << exponent)).min(ENROLL_RETRY_CAP.as_secs()))
}

/// 启动时如果还没有链路，自动申请；失败按指数退避重试（凭证错则不重试）。
pub fn spawn_enroll(state: Arc<AppState>) {
    // 自动化测试/离线环境：SDW_RELAY_ENROLL=0 不向跳板机申请。
    if std::env::var("SDW_RELAY_ENROLL")
        .map(|v| v.trim() == "0")
        .unwrap_or(false)
    {
        return;
    }
    tokio::spawn(async move {
        if enroll_config(&state.home).is_none() {
            return;
        }
        let mut wait = Duration::from_secs(3);
        let mut failures = 0u32;
        loop {
            tokio::time::sleep(wait).await;
            let cfg = state
                .relay
                .cfg
                .read()
                .map(|v| v.clone())
                .unwrap_or_default();
            if cfg.enabled && !cfg.host.is_empty() {
                return; // 已经有链路了
            }
            if state.relay.enroll_permanent.load(Ordering::Relaxed) {
                return;
            }
            if let Err(e) = enroll_now(&state).await {
                failures = failures.saturating_add(1);
                wait = enroll_retry_delay(failures, &e);
            } else {
                return;
            }
        }
    });
}

// ---------------------------------------------------------------- 运行时状态

#[derive(Debug, Default, Clone)]
pub struct PublicProbe {
    pub ok: bool,
    pub checked: Option<Instant>,
    pub latency_ms: u64,
    pub error: String,
}

#[derive(Default)]
pub struct RelayRuntime {
    pub cfg: RwLock<RelayConfig>,
    listening: AtomicBool,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    frpc: tokio::sync::Mutex<Option<tokio::process::Child>>,
    hits: Mutex<Vec<Instant>>,
    last_error: Mutex<String>,
    frpc_note: Mutex<String>,
    enroll_error: Mutex<String>,
    enroll_last: Mutex<Option<Instant>>,
    enroll_permanent: AtomicBool,
    probe: Mutex<PublicProbe>,
}

impl std::fmt::Debug for RelayRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayRuntime").finish_non_exhaustive()
    }
}

impl RelayRuntime {
    pub fn allow_pair(&self) -> bool {
        let now = Instant::now();
        let mut list = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|t| now.duration_since(*t) < PAIR_WINDOW);
        if list.len() >= PAIR_MAX {
            return false;
        }
        list.push(now);
        true
    }

    fn set_error(&self, msg: impl Into<String>) {
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = msg.into();
    }

    fn error(&self) -> String {
        self.last_error
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    fn note(&self, msg: impl Into<String>) {
        *self.frpc_note.lock().unwrap_or_else(|e| e.into_inner()) = msg.into();
    }

    fn note_text(&self) -> String {
        self.frpc_note.lock().map(|v| v.clone()).unwrap_or_default()
    }

    fn set_enroll_error(&self, msg: impl Into<String>) {
        *self.enroll_error.lock().unwrap_or_else(|e| e.into_inner()) = msg.into();
    }

    fn enroll_error_text(&self) -> String {
        self.enroll_error
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    fn mark_enroll_attempt(&self) {
        *self.enroll_last.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    fn set_probe(&self, ok: bool, latency_ms: u64, error: impl Into<String>) {
        let mut p = self.probe.lock().unwrap_or_else(|e| e.into_inner());
        p.ok = ok;
        p.latency_ms = latency_ms;
        p.error = error.into();
        p.checked = Some(Instant::now());
    }

    fn reset_probe(&self) {
        *self.probe.lock().unwrap_or_else(|e| e.into_inner()) = PublicProbe::default();
    }

    fn probe_snapshot(&self) -> PublicProbe {
        self.probe.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------- frpc

fn frpc_binary(home: &Path) -> Option<PathBuf> {
    let explicit = std::env::var_os("SDW_FRPC").map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path_env = std::env::var_os("PATH");
    find_frpc(
        explicit.as_deref(),
        home,
        exe_dir.as_deref(),
        path_env.as_deref(),
    )
}

fn find_frpc(
    explicit: Option<&Path>,
    home: &Path,
    exe_dir: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }
    let names: &[&str] = if cfg!(windows) {
        &["frpc.exe", "frpc"]
    } else {
        &["frpc"]
    };
    let home_bin = home.join("bin");
    for name in names {
        let p = home_bin.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = exe_dir {
        dirs.push(dir.to_path_buf());
    }
    if let Some(path) = path_env {
        dirs.extend(std::env::split_paths(path));
    }
    for dir in dirs {
        for name in names {
            let p = dir.join(name);
            if !p.is_file() {
                continue;
            }
            // 安装目录里那份只当模板：直接运行会被锁住，覆盖安装就写不进去。
            if let Some(dst) = sync_frpc(&p, &home_bin) {
                return Some(dst);
            }
            return Some(p);
        }
    }
    None
}

fn sync_frpc(src: &Path, home_bin: &Path) -> Option<PathBuf> {
    std::fs::create_dir_all(home_bin).ok()?;
    let name = src.file_name()?;
    let dst = home_bin.join(name);
    let same = std::fs::metadata(src).ok().map(|m| m.len())
        == std::fs::metadata(&dst).ok().map(|m| m.len());
    if !same {
        std::fs::copy(src, &dst).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755));
        }
    }
    Some(dst)
}

fn frpc_config_text(home: &Path, cfg: &RelayConfig) -> String {
    let listen: SocketAddr = cfg
        .listen
        .parse()
        .unwrap_or_else(|_| DEFAULT_LISTEN.parse().unwrap());
    let ca = home.join("frp-ca.pem");
    let log = home.join("logs").join("frpc.log");
    format!(
        "serverAddr = {:?}\n\
         serverPort = {}\n\
         user = {:?}\n\
         loginFailExit = false\n\
         \n\
         [transport.tls]\n\
         enable = true\n\
         serverName = {:?}\n\
         trustedCaFile = {:?}\n\
         \n\
         [auth]\n\
         token = {:?}\n\
         \n\
         [log]\n\
         to = {:?}\n\
         level = \"info\"\n\
         maxDays = 3\n\
         \n\
         [[proxies]]\n\
         name = \"sdw\"\n\
         type = \"tcp\"\n\
         localIP = \"127.0.0.1\"\n\
         localPort = {}\n\
         remotePort = {}\n",
        cfg.frp.server.trim(),
        cfg.frp.port,
        cfg.link_id,
        cfg.frp.sni.trim(),
        ca.to_string_lossy().replace('\\', "\\\\"),
        cfg.frp.token,
        log.to_string_lossy().replace('\\', "\\\\"),
        listen.port(),
        cfg.frp.remote_port,
    )
}

async fn stop_frpc(state: &AppState) {
    let mut guard = state.relay.frpc.lock().await;
    if let Some(mut child) = guard.take() {
        let _ = child.kill().await;
    }
}

/// 上一次进程被强杀（kill -9 / 崩溃）时，frpc 会变成孤儿继续登录；
/// 多个 frpc 抢同一条隧道会让 frps 不停踢掉对方。启动新 frpc 前先清掉旧的。
fn kill_stale_frpc(conf: &Path) {
    let conf = conf.to_string_lossy().to_string();
    #[cfg(unix)]
    {
        let Ok(rd) = std::fs::read_dir("/proc") else {
            return;
        };
        for entry in rd.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.parse::<i32>().ok())
            else {
                continue;
            };
            if pid == std::process::id() as i32 {
                continue;
            }
            let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let cmd = String::from_utf8_lossy(&cmd).replace('\0', " ");
            if cmd.contains("frpc") && cmd.contains(&conf) {
                // 不引 libc：用 kill(1)，失败也无所谓。
                let _ = std::process::Command::new("kill")
                    .arg("-TERM")
                    .arg(pid.to_string())
                    .output();
                crate::logging::log(
                    crate::logging::Level::Warn,
                    "relay_stale_frpc",
                    json!({"pid": pid}),
                );
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "Get-CimInstance Win32_Process -Filter \"Name='frpc.exe'\" | \
             Where-Object {{ $_.CommandLine -like '*{}*' -and $_.ProcessId -ne {} }} | \
             ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
            conf.replace('\\', "\\\\").replace('\'', "''"),
            std::process::id()
        );
        let _ = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .creation_flags(0x0800_0000)
            .output();
    }
}

async fn start_frpc(state: &AppState, cfg: &RelayConfig) {
    stop_frpc(state).await;
    let Some(bin) = frpc_binary(&state.home) else {
        state.relay.note(MISSING_FRPC_NOTE);
        return;
    };
    if !cfg.frp.ca_pem.trim().is_empty() {
        let _ = std::fs::write(state.home.join("frp-ca.pem"), cfg.frp.ca_pem.trim());
    }
    let conf = state.home.join("frpc.toml");
    if let Err(e) = std::fs::write(&conf, frpc_config_text(&state.home, cfg)) {
        state.relay.set_error(format!("写 frpc.toml 失败：{e}"));
        return;
    }
    kill_stale_frpc(&conf);
    let mut cmd = tokio::process::Command::new(&bin);
    cmd.arg("-c")
        .arg(&conf)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    match cmd.spawn() {
        Ok(child) => {
            *state.relay.frpc.lock().await = Some(child);
            state
                .relay
                .note(format!("frpc 已启动 → {}:{}", cfg.frp.server, cfg.frp.port));
            crate::logging::log(
                crate::logging::Level::Info,
                "relay_frpc_started",
                json!({"bin": bin.to_string_lossy(), "server": cfg.frp.server, "port": cfg.frp.port}),
            );
        }
        Err(e) => {
            state.relay.set_error(format!("启动 frpc 失败：{e}"));
            crate::logging::log(
                crate::logging::Level::Error,
                "relay_frpc_failed",
                json!({"error": e.to_string()}),
            );
        }
    }
}

pub async fn frpc_running(state: &AppState) -> bool {
    let mut guard = state.relay.frpc.lock().await;
    match guard.as_mut() {
        Some(child) => !matches!(child.try_wait(), Ok(Some(_)) | Err(_)),
        None => false,
    }
}

// ---------------------------------------------------------------- 启动/自检

/// 读 relay.json → 起公网监听 → 起 frpc。配置改了直接调这个即可，不用重启应用。
pub async fn apply(state: &Arc<AppState>) -> anyhow::Result<()> {
    let mut cfg = load(&state.home);
    if cfg.enabled && cfg.probe_secret.trim().is_empty() {
        cfg.probe_secret = new_secret();
        save_to_disk(&state.home, &cfg)?;
    }
    if let Ok(mut cur) = state.relay.cfg.write() {
        *cur = cfg.clone();
    }
    {
        let mut task = state.relay.task.lock().await;
        if let Some(t) = task.take() {
            t.abort();
        }
    }
    state.relay.listening.store(false, Ordering::Relaxed);
    stop_frpc(state).await;

    let addr: SocketAddr = cfg
        .listen
        .parse()
        .map_err(|e| anyhow::anyhow!("中转监听地址不合法：{e}"))?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| anyhow::anyhow!("公网监听 {addr} 绑定失败：{e}"))?;
    let app = crate::http::public_router(state.clone());
    let handle = tokio::spawn(async move {
        if let Err(e) = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        {
            crate::logging::log(
                crate::logging::Level::Error,
                "relay_listener_exit",
                json!({"error": e.to_string()}),
            );
        }
    });
    *state.relay.task.lock().await = Some(handle);
    state.relay.listening.store(true, Ordering::Relaxed);
    state.relay.set_error("");
    crate::logging::log(
        crate::logging::Level::Info,
        "relay_listening",
        json!({"listen": cfg.listen, "host": cfg.host, "link": cfg.link_id}),
    );
    if cfg.enabled && !cfg.host.is_empty() {
        start_frpc(state, &cfg).await;
    } else {
        state.relay.note("中转未启用");
    }
    state.relay.reset_probe();
    Ok(())
}

/// 后台守护 frpc：挂了就重拉，别让公网入口静默失效。
pub fn spawn_supervisor(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(8));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let cfg = state
                .relay
                .cfg
                .read()
                .map(|v| v.clone())
                .unwrap_or_default();
            if !cfg.enabled || cfg.host.is_empty() {
                continue;
            }
            if !frpc_running(&state).await {
                crate::logging::log(crate::logging::Level::Warn, "relay_frpc_restart", json!({}));
                start_frpc(&state, &cfg).await;
            }
        }
    });
}

/// 自检 proof：`sha256(secret ":" nonce)`。别的机器抢到同一条链路也答不出。
fn probe_proof(secret: &str, nonce: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hasher.update(b":");
    hasher.update(nonce.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn probe_request_proof(secret: &str, nonce: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hasher.update(b":request:");
    hasher.update(nonce.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|part| {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        (name == key).then_some(value)
    })
}

fn sanitize_nonce(raw: &str) -> String {
    raw.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(64)
        .collect()
}

fn verify_echo_request(state: &AppState, req: &Request) -> bool {
    let nonce = sanitize_nonce(query_value(req.uri().query().unwrap_or(""), "nonce").unwrap_or(""));
    if nonce.is_empty() {
        return false;
    }
    let secret = state
        .relay
        .cfg
        .read()
        .map(|value| value.probe_secret.clone())
        .unwrap_or_default();
    if secret.trim().is_empty() {
        return false;
    }
    let Some(provided) = req
        .headers()
        .get(ECHO_PROOF_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    else {
        return false;
    };
    let expected = probe_request_proof(&secret, &nonce);
    constant_time_eq(provided.as_bytes(), expected.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn echo_proof(state: &AppState, nonce: &str) -> String {
    let secret = state
        .relay
        .cfg
        .read()
        .map(|v| v.probe_secret.clone())
        .unwrap_or_default();
    probe_proof(&secret, nonce)
}

async fn run_public_probe(state: &AppState) -> Result<u64, String> {
    let cfg = state
        .relay
        .cfg
        .read()
        .map(|v| v.clone())
        .unwrap_or_default();
    if !cfg.enabled || cfg.host.trim().is_empty() {
        return Err("中转未启用".into());
    }
    let http = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .build()
        .map_err(|e| format!("创建自检客户端失败：{e}"))?;
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let request_proof = probe_request_proof(&cfg.probe_secret, &nonce);
    let url = format!(
        "https://{}/api/v1/relay/echo?nonce={}",
        cfg.host.trim(),
        nonce
    );
    let started = Instant::now();
    let resp = http
        .get(&url)
        .header(ECHO_PROOF_HEADER, request_proof)
        .send()
        .await
        .map_err(|e| short_err(&e))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("公网入口返回 HTTP {}", status.as_u16()));
    }
    let expected = probe_proof(&cfg.probe_secret, &nonce);
    if !body.contains(&expected) {
        return Err("公网入口返回的 proof 不匹配（链路可能指向别的机器）".into());
    }
    Ok(started.elapsed().as_millis() as u64)
}

fn short_err(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "公网入口超时".into();
    }
    if error.is_connect() {
        return format!("连不上公网入口：{error}");
    }
    let text = error.to_string();
    text.chars().take(160).collect()
}

async fn refresh_probe(state: &AppState) {
    let before = state.relay.probe_snapshot();
    let host = state
        .relay
        .cfg
        .read()
        .map(|v| v.host.clone())
        .unwrap_or_default();
    match run_public_probe(state).await {
        Ok(ms) => {
            let recovered = before.checked.is_some() && !before.ok;
            state.relay.set_probe(true, ms, "");
            if recovered {
                crate::logging::log(
                    crate::logging::Level::Info,
                    "relay_probe_recovered",
                    json!({"host": host, "latency_ms": ms}),
                );
            }
        }
        Err(e) => {
            // 同一种失败只记一次，别每 60 秒刷屏
            let repeat = before.checked.is_some() && !before.ok && before.error == e;
            state.relay.set_probe(false, 0, e.clone());
            if !repeat {
                crate::logging::log(
                    crate::logging::Level::Warn,
                    "relay_probe_failed",
                    json!({"host": host, "error": e}),
                );
            }
        }
    }
}

/// 后台隔一会儿自检一次；状态在 `/api/v1/relay/status` 里。
pub fn spawn_probe(state: Arc<AppState>) {
    let secs = std::env::var("SDW_RELAY_PROBE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v >= 10)
        .unwrap_or(PROBE_INTERVAL.as_secs());
    tokio::spawn(async move {
        // 第一次留 15 秒：frpc 才刚起来，立刻探会误报一条「自检失败」。
        let mut tick = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(15),
            Duration::from_secs(secs),
        );
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let cfg = state
                .relay
                .cfg
                .read()
                .map(|v| v.clone())
                .unwrap_or_default();
            if !cfg.enabled || cfg.host.trim().is_empty() {
                state.relay.reset_probe();
                continue;
            }
            if !frpc_running(&state).await {
                state.relay.set_probe(false, 0, "frpc 未运行");
                continue;
            }
            refresh_probe(&state).await;
        }
    });
}

/// 服务启动时调用一次：应用已有配置 + 拉起后台任务。
pub async fn startup(state: Arc<AppState>) {
    if let Err(e) = apply(&state).await {
        state.relay.set_error(e.to_string());
        crate::logging::log(
            crate::logging::Level::Warn,
            "relay_apply_failed",
            json!({"error": e.to_string()}),
        );
    }
    spawn_enroll(state.clone());
    spawn_supervisor(state.clone());
    spawn_probe(state);
}

// ---------------------------------------------------------------- 状态/接口

pub fn status(state: &AppState) -> sdw_contract::dto::RelayStatusResponse {
    let cfg = state
        .relay
        .cfg
        .read()
        .map(|v| v.clone())
        .unwrap_or_default();
    let probe = state.relay.probe_snapshot();
    sdw_contract::dto::RelayStatusResponse {
        enabled: cfg.enabled && !cfg.host.is_empty(),
        host: cfg.host.clone(),
        public_url: public_url(&cfg),
        link_id: cfg.link_id.clone(),
        listen: cfg.listen.clone(),
        listening: state.relay.listening(),
        frpc_running: false,
        frpc_note: state.relay.note_text(),
        last_error: state.relay.error(),
        machine_id: machine_id(&state.home),
        probe_ok: probe.ok,
        probe_checked_secs: probe.checked.map(|t| t.elapsed().as_secs()),
        probe_latency_ms: probe.latency_ms,
        probe_error: probe.error,
        enroll_configured: enroll_config(&state.home).is_some(),
        enroll_error: state.relay.enroll_error_text(),
        frp_server: cfg.frp.server,
        frp_port: cfg.frp.port,
        remote_port: cfg.frp.remote_port,
    }
}

/// 公网边界监听地址（P2P 隧道和 frpc 都指向它）。
pub fn edge_addr(state: &AppState) -> String {
    state
        .relay
        .cfg
        .read()
        .map(|v| v.listen.clone())
        .unwrap_or_else(|_| DEFAULT_LISTEN.to_string())
}

/// 公网入口地址；没有链路或 frpc 未运行时为空。配对码面板用它显示外网地址。
pub async fn ready_public_url(state: &AppState) -> Option<String> {
    let cfg = state.relay.cfg.read().ok()?.clone();
    if !cfg.enabled || cfg.host.is_empty() || !state.relay.listening() || !frpc_running(state).await
    {
        return None;
    }
    Some(format!("https://{}/", cfg.host.trim()))
}

/// 手动触发一次公网自检（状态接口 `?probe=1`）。
pub async fn probe_now(state: &AppState) {
    refresh_probe(state).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_denies_desktop_only_routes() {
        for path in [
            "/api/v1/devices",
            "/api/v1/devices/pairing-codes",
            "/api/v1/devices/abc/revoke",
            "/api/v1/cost/pending",
            "/api/v1/cost/cost_1/decision",
            "/api/v1/relay/status",
            "/api/v1/diagnostics",
            "/api/v1/diagnostics/log-upload",
            "/api/v1/logs/upload",
            "/api/v1/platforms/x/login",
            "/api/v1/platforms/x/login/abc",
        ] {
            assert!(denied_on_edge(path), "{path} 应该在公网入口被拒");
        }
        for path in [
            "/api/v1/devices/pair",
            "/api/v1/health",
            "/api/v1/relay/echo",
            "/api/v1/projects",
            "/api/v1/jobs",
            "/api/v1/lan/info",
            "/api/v1/update/status",
            "/api/v1/update/check",
            "/api/v1/update/apply",
            "/api/v1/update/mobile.apk",
            "/ui/",
        ] {
            assert!(!denied_on_edge(path), "{path} 不该被拒");
        }
    }

    #[test]
    fn machine_id_shape_is_valid() {
        let id = new_machine_id();
        assert!(id.starts_with("pc-"), "{id}");
        assert_eq!(id.len(), 19, "{id}");
        assert!(valid_machine_id(&id));
        assert!(valid_machine_id("  pc-0123456789abcdef\n"));
        assert!(!valid_machine_id("pc"));
        assert!(!valid_machine_id("pc-0123456789abcdef/../x"));
        assert!(!valid_machine_id(&"a".repeat(65)));
    }

    #[test]
    fn relay_config_rejects_non_loopback_listen() {
        let mut cfg = RelayConfig {
            enabled: true,
            host: "abc.sdw.example.com".into(),
            link_id: "abc".into(),
            ..RelayConfig::default()
        };
        cfg.frp.server = "example.com".into();
        cfg.frp.remote_port = 5560;
        cfg.listen = "0.0.0.0:18466".into();
        assert!(validate(cfg).is_err());

        let mut ok = RelayConfig {
            enabled: true,
            host: "https://abc.sdw.example.com/".into(),
            link_id: "abc".into(),
            ..RelayConfig::default()
        };
        ok.frp.server = "example.com".into();
        ok.frp.remote_port = 5560;
        let cfg = validate(ok).unwrap();
        assert_eq!(cfg.host, "abc.sdw.example.com");
        assert_eq!(cfg.listen, "127.0.0.1:18466");
    }

    #[test]
    fn probe_proof_is_keyed_and_stable() {
        let a = probe_proof("secret-a", "nonce-1");
        let b = probe_proof("secret-a", "nonce-1");
        let c = probe_proof("secret-b", "nonce-1");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64);
        assert_ne!(
            probe_request_proof("secret-a", "nonce-1"),
            a,
            "入站自检凭据不能从公开响应 proof 推导"
        );
    }

    #[test]
    fn frpc_config_uses_loopback_and_remote_port() {
        let home = std::env::temp_dir().join(format!("sdw-relay-{}", uuid::Uuid::new_v4()));
        let cfg = RelayConfig {
            enabled: true,
            host: "abc.sdw.example.com".into(),
            link_id: "abc".into(),
            listen: "127.0.0.1:18466".into(),
            frp: FrpConfig {
                server: "example.com".into(),
                port: 443,
                sni: "t-9f3c2a.invalid".into(),
                token: "tok".into(),
                remote_port: 5562,
                ca_pem: String::new(),
            },
            probe_secret: "s".into(),
        };
        let text = frpc_config_text(&home, &cfg);
        assert!(text.contains("localPort = 18466"), "{text}");
        assert!(text.contains("remotePort = 5562"), "{text}");
        assert!(text.contains("serverName = \"t-9f3c2a.invalid\""), "{text}");
        assert!(text.contains("serverAddr = \"example.com\""), "{text}");
    }

    #[test]
    fn frpc_lookup_prefers_home_then_syncs_bundled_copy() {
        let root = std::env::temp_dir().join(format!("sdw-frpc-{}", uuid::Uuid::new_v4()));
        let home = root.join("home");
        let home_bin = home.join("bin");
        let explicit_dir = root.join("explicit");
        let path_dir = root.join("path");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&explicit_dir).unwrap();
        std::fs::create_dir_all(&path_dir).unwrap();
        let name = if cfg!(windows) { "frpc.exe" } else { "frpc" };
        let explicit = explicit_dir.join(name);
        let bundled = home.join(name);
        let from_path = path_dir.join(name);
        std::fs::write(&explicit, b"explicit").unwrap();
        std::fs::write(&bundled, b"bundled").unwrap();
        std::fs::write(&from_path, b"path").unwrap();

        assert_eq!(
            find_frpc(Some(&explicit), &home, Some(&home), None),
            Some(explicit.clone())
        );
        let path_env = std::env::join_paths([&path_dir]).unwrap();
        assert_eq!(
            find_frpc(None, &home, Some(&home), Some(path_env.as_os_str())),
            Some(home_bin.join(name))
        );
        assert_eq!(std::fs::read(home_bin.join(name)).unwrap(), b"bundled");

        std::fs::write(home_bin.join(name), b"existing").unwrap();
        assert_eq!(
            find_frpc(None, &home, Some(&home), Some(path_env.as_os_str())),
            Some(home_bin.join(name))
        );
        assert_eq!(std::fs::read(home_bin.join(name)).unwrap(), b"existing");

        std::fs::remove_file(home_bin.join(name)).unwrap();
        std::fs::remove_file(&bundled).unwrap();
        assert_eq!(
            find_frpc(None, &home, Some(&home), Some(path_env.as_os_str())),
            Some(home_bin.join(name))
        );
        assert_eq!(
            std::fs::read(home_bin.join(name)).unwrap(),
            std::fs::read(&from_path).unwrap()
        );
        assert_eq!(
            find_frpc(
                Some(&explicit_dir.join("missing")),
                &root.join("empty-home"),
                None,
                None
            ),
            None
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

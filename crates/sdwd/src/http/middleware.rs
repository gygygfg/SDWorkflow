use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

use crate::logging::{self, Level};

use crate::http::error::HttpError;
use crate::state::AppState;

#[derive(Debug, Clone)]
pub struct RequestId(pub String);

/// 所有响应都带 `X-Request-Id`，错误体里也带同一个值。
pub async fn request_id(mut req: Request, next: Next) -> Response {
    let id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("req_{}", Uuid::now_v7().simple()));

    req.extensions_mut().insert(RequestId(id.clone()));
    let mut resp = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        resp.headers_mut().insert("x-request-id", value);
    }
    resp
}

/// 请求日志：默认只记 5xx 和 >=1s 的慢请求；`SDW_LOG_REQUESTS=1` 记录全部。
/// 只记路径，不记 query 值/请求体，避免文件名、token 等进入日志。
pub async fn log_requests(req: Request, next: Next) -> Response {
    let started = std::time::Instant::now();
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let has_query = req.uri().query().is_some();
    let request_id = req.extensions().get::<RequestId>().map(|id| id.0.clone());
    let response = next.run(req).await;
    let ms = started.elapsed().as_millis() as u64;
    let status = response.status().as_u16();
    if status >= 500 || ms >= 1000 || logging::requests_enabled() {
        logging::log(
            if status >= 500 {
                Level::Warn
            } else {
                Level::Info
            },
            "http_request",
            serde_json::json!({
                "method": method.as_str(),
                "path": path,
                "query": has_query,
                "status": status,
                "ms": ms,
                "request_id": request_id,
            }),
        );
    }
    response
}

/// 设备 token 鉴权。
///
/// - 配置 `SDW_TOKEN` 时，本机与局域网业务接口都要求管理 token 或设备 token。
/// - 未配置 `SDW_TOKEN` 时，回环本机直接放行；自签 HTTPS 暴露到局域网后，
///   非回环请求必须携带已配对设备 token，避免为了手机配对而裸奔整个 API。
pub async fn auth(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let relay = crate::relay::is_relay(&req);
    let path = req.uri().path();
    if is_public(path) && (!relay || is_relay_bootstrap(path)) {
        return next.run(req).await;
    }

    let Some(expected) = state.token.as_deref() else {
        // 公网中转入口永远不能退化成无鉴权；即使进程没配全局 SDW_TOKEN，
        // 也必须携带已配对设备 token。配对/探针自检由各自的凭据校验。
        if !relay && (!state.require_device_auth_remote || !is_remote_request(&req)) {
            return next.run(req).await;
        }
        let provided = bearer(req.headers()).or_else(|| cookie(req.headers(), "sdw_token"));
        if let Some(token) = provided.as_deref() {
            match state.devices.authenticate(token) {
                Ok(Some(_device)) => return next.run(req).await,
                Ok(None) => {}
                Err(error) => eprintln!("设备 token 校验失败: {error}"),
            }
        }
        let request_id = req
            .extensions()
            .get::<RequestId>()
            .map(|r| r.0.clone())
            .unwrap_or_default();
        let mut resp = HttpError::unauthorized("远程访问需要先完成手机配对")
            .with_request_id(request_id)
            .into_response();
        resp.headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return resp;
    };

    let provided = bearer(req.headers()).or_else(|| cookie(req.headers(), "sdw_token"));
    let admin = provided
        .as_deref()
        .map(|token| constant_time_eq(token.as_bytes(), expected.as_bytes()))
        .unwrap_or(false);
    if admin {
        return next.run(req).await;
    }

    // 除全局 SDW_TOKEN 外，接受未撤销的设备 token（哈希匹配，顺带刷新 last_seen_at）。
    if let Some(token) = provided.as_deref() {
        match state.devices.authenticate(token) {
            Ok(Some(_device)) => return next.run(req).await,
            Ok(None) => {}
            Err(error) => eprintln!("device token 校验失败: {error}"),
        }
    }

    let request_id = req
        .extensions()
        .get::<RequestId>()
        .map(|r| r.0.clone())
        .unwrap_or_default();
    let mut resp = HttpError::unauthorized("缺少或无效的设备 token")
        .with_request_id(request_id)
        .into_response();
    resp.headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    resp
}

fn is_remote_request(req: &Request) -> bool {
    if crate::relay::is_relay(req) {
        return true;
    }
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| !addr.ip().is_loopback())
        .unwrap_or(false)
}

fn is_public(path: &str) -> bool {
    matches!(
        path,
        "/health"
            | "/api/v1/health"
            | "/api/v1/openapi.json"
            | "/lan/info"
            | "/lan/ca.pem"
            | "/api/v1/lan/info"
            | "/api/v1/lan/ca.pem"
            // 手机兑换配对码发生在持有 token 之前。
            | "/api/v1/devices/pair"
            // 公网自检：只需要 nonce，返回本机密钥签的 proof。
            | "/api/v1/relay/echo"
            | "/"
            | "/ui"
    ) || path.starts_with("/ui/")
}

/// 公网入口也允许在持有 token 之前访问的两类引导接口：
///
/// - 配对兑换由一次性配对码校验；
/// - 中转自检由 `relay::edge` 校验请求 proof，且响应不含本机信息。
fn is_relay_bootstrap(path: &str) -> bool {
    matches!(path, "/api/v1/devices/pair" | "/api/v1/relay/echo")
}

/// 回环连接打开 UI 文档时，自动下发设备 token 的 Cookie。
///
/// 桌面壳和服务在同一台机器上：窗口从 `127.0.0.1` 打开 `/ui/`。如果设置了
/// `SDW_TOKEN`，页面里的每个 API/图片请求都会 401，桌面端会完全不可用。
/// 这里只对**回环连接 + UI 文档**补一个 HttpOnly Cookie，远程 LAN/手机仍然
/// 必须自己带 Bearer 或 Cookie。
pub async fn loopback_ui_cookie(
    State(state): State<Arc<AppState>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    req: Request,
    next: Next,
) -> Response {
    let Some(token) = state.token.as_deref() else {
        return next.run(req).await;
    };
    // 公网入口：来源是 frpc 的回环连接，绝不能当桌面本机发管理 token。
    if crate::relay::is_relay(&req) {
        return next.run(req).await;
    }
    let loopback = peer
        .map(|ConnectInfo(addr)| addr.ip().is_loopback())
        .unwrap_or(false);
    let issue = loopback
        && req.method() == Method::GET
        && is_ui_document(req.uri().path())
        && !cookie(req.headers(), "sdw_token")
            .as_deref()
            .map(|value| constant_time_eq(value.as_bytes(), token.as_bytes()))
            .unwrap_or(false);

    let mut resp = next.run(req).await;
    if issue {
        let value = format!(
            "sdw_token={}; Path=/; HttpOnly; SameSite=Strict",
            percent_encode(token)
        );
        if let Ok(value) = HeaderValue::from_str(&value) {
            resp.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    resp
}

/// UI 文档不缓存：覆盖安装后浏览器/Android WebView 不能拿旧的 index.html 去引用
/// 已经被替换掉的哈希资源。
pub async fn ui_no_store(req: Request, next: Next) -> Response {
    let document =
        matches!(req.method(), &Method::GET | &Method::HEAD) && is_ui_document(req.uri().path());
    let mut resp = next.run(req).await;
    if document {
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

fn is_ui_document(path: &str) -> bool {
    matches!(path, "/" | "/ui" | "/ui/" | "/ui/index.html")
}

/// Cookie 值里只保留 RFC 3986 unreserved 字符，其余按 UTF-8 字节转义。
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = value.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let token = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))?;
    let token = token.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix(&format!("{name}=")) {
            if !value.is_empty() {
                return Some(percent_decode(value).unwrap_or_else(|| value.to_string()));
            }
        }
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_matches() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }

    #[test]
    fn bearer_parsing_is_strict_about_scheme() {
        let mut h = HeaderMap::new();
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer abc"),
        );
        assert_eq!(bearer(&h).as_deref(), Some("abc"));
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert!(bearer(&h).is_none());
    }

    #[test]
    fn cookie_parsing_finds_named_value() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; sdw_token=xyz; b=2"),
        );
        assert_eq!(cookie(&h, "sdw_token").as_deref(), Some("xyz"));
        assert!(cookie(&h, "missing").is_none());
    }

    #[test]
    fn public_paths_are_limited() {
        assert!(is_public("/health"));
        assert!(is_public("/api/v1/health"));
        assert!(is_public("/ui"));
        assert!(is_public("/ui/index.html"));
        assert!(is_public("/api/v1/devices/pair"));
        assert!(is_public("/api/v1/lan/info"));
        assert!(is_public("/api/v1/lan/ca.pem"));
        assert!(!is_public("/api/v1/devices"));
        assert!(!is_public("/api/v1/devices/pairing-codes"));
        assert!(!is_public("/api/v1/projects"));
    }

    #[test]
    fn cookie_round_trips_special_tokens() {
        for token in ["abc", "abc-_.~", "空格 token", "a;b=c,d", "100%"] {
            let encoded = percent_encode(token);
            for invalid in [';', '=', ',', ' ', '\r', '\n', '"'] {
                assert!(!encoded.contains(invalid), "{encoded} 含有 {invalid:?}");
            }
            assert_eq!(percent_decode(&encoded).as_deref(), Some(token));
        }
    }

    #[test]
    fn ui_documents_are_exact() {
        assert!(is_ui_document("/"));
        assert!(is_ui_document("/ui"));
        assert!(is_ui_document("/ui/"));
        assert!(!is_ui_document("/ui/assets/app.js"));
        assert!(!is_ui_document("/api/v1/projects"));
    }

    #[test]
    fn only_non_loopback_connections_are_remote() {
        let mut req = Request::builder()
            .uri("/api/v1/projects")
            .body(axum::body::Body::empty())
            .unwrap();
        assert!(!is_remote_request(&req));
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 5000))));
        assert!(!is_remote_request(&req));
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([192, 168, 1, 20], 5000))));
        assert!(is_remote_request(&req));
    }
}

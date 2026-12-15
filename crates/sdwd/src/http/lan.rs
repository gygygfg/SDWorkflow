//! 局域网引导接口：证书指纹与 CA 下载。
//!
//! 这两个接口不属于业务 API（`/api/v1`），只用于设备建立信任：
//! - `GET /lan/info`：版本、证书指纹、HTTPS 地址候选；不返回 token。
//! - `GET /lan/ca.pem`：自签 CA；外部证书模式没有 CA，返回 404。
//!
//! 安全边界：非回环 HTTPS 启动时要求 `SDW_TOKEN`（见 main.rs），设备 token
//! 鉴权在 `http::middleware::auth`；这里只暴露公开的证书与配对能力信息。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::Response;
use axum::Json;
use serde_json::json;

use sdw_contract::envelope::Data;

use crate::http::error::HttpError;
use crate::http::extractors::ReqId;
use crate::state::AppState;

pub async fn info(State(state): State<Arc<AppState>>, req: ReqId) -> Json<Data<serde_json::Value>> {
    let home = &state.home;
    let fingerprint = crate::tls::read_fingerprint(home);
    let ca_exists = crate::tls::ca_pem_path(home).is_file();
    let external_tls =
        std::env::var("SDW_TLS_CERT").is_ok() && std::env::var("SDW_TLS_KEY").is_ok();
    let https_port = std::env::var("SDW_TLS_ADDR")
        .ok()
        .and_then(|addr| addr.rsplit_once(':').map(|(_, port)| port.to_string()))
        .or_else(|| (external_tls || fingerprint.is_some()).then(|| "8443".to_string()));
    let https_port: Option<u16> = https_port.and_then(|port| port.parse().ok());
    let lan_ip = crate::tls::lan_ipv4();
    let urls: Vec<String> = match (https_port, lan_ip.clone()) {
        (Some(port), Some(ip)) => vec![format!("https://{ip}:{port}/ui/")],
        _ => Vec::new(),
    };
    let pairing_supported = state.devices.pairing_supported();

    Json(Data::with_request_id(
        json!({
            "name": crate::tls::hostname(),
            "version": state.version,
            "http_port": std::env::var("SDW_ADDR")
                .ok()
                .and_then(|addr| addr.rsplit_once(':').map(|(_, port)| port.parse::<u16>().ok()))
                .flatten(),
            "https_port": https_port,
            "tls": external_tls || fingerprint.is_some(),
            "trust": if fingerprint.is_some() { "pin" } else if external_tls { "system" } else { "none" },
            "fingerprint": fingerprint,
            "ca_url": ca_exists.then_some("/lan/ca.pem"),
            "urls": urls,
            "pair_required": pairing_supported || state.token.is_some(),
            "pairing_supported": pairing_supported,
            "mdns": {},
        }),
        req.0,
    ))
}

pub async fn ca_pem(State(state): State<Arc<AppState>>) -> Result<Response, HttpError> {
    let path = crate::tls::ca_pem_path(&state.home);
    let bytes = std::fs::read(&path)
        .map_err(|_| HttpError::not_found("当前实例没有本地 CA（外部证书模式或还没生成）"))?;
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-pem-file"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

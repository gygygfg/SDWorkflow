//! 公网中转状态与自检应答。
//!
//! - `GET /api/v1/relay/status`：桌面本机看链路/进程/端到端自检状态；
//!   公网入口一律 403（见 `relay::edge`）。
//! - `GET /api/v1/relay/echo?nonce=...`：公开的 proof 应答，只用于
//!   「经公网访问自己」的自检，不泄露任何本机信息。

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use sdw_contract::dto::RelayStatusResponse;
use sdw_contract::envelope::Data;

use crate::http::extractors::ReqId;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct StatusQuery {
    #[serde(default)]
    pub probe: u8,
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    Query(query): Query<StatusQuery>,
    req: ReqId,
) -> Json<Data<RelayStatusResponse>> {
    if query.probe != 0 {
        crate::relay::probe_now(&state).await;
    }
    let mut out = crate::relay::status(&state);
    out.frpc_running = crate::relay::frpc_running(&state).await;
    Json(Data::with_request_id(out, req.0))
}

#[derive(Debug, Deserialize)]
pub struct EchoQuery {
    #[serde(default)]
    pub nonce: String,
}

pub async fn echo(
    State(state): State<Arc<AppState>>,
    Query(query): Query<EchoQuery>,
) -> Json<serde_json::Value> {
    let nonce: String = query
        .nonce
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(64)
        .collect();
    Json(json!({ "data": { "proof": crate::relay::echo_proof(&state, &nonce) } }))
}

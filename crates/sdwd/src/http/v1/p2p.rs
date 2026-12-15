//! 公网 P2P 状态与 ticket。
//!
//! - `GET /api/v1/p2p/status`：是否就绪、用的哪个 relay、候选地址；
//! - `GET /api/v1/p2p/info`：带完整 ticket（需要设备 token），手机靠它拨号。

use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_contract::dto::{P2pInfoResponse, P2pStatusResponse};
use sdw_contract::envelope::Data;

use crate::http::error::HttpError;
use crate::http::extractors::ReqId;
use crate::state::AppState;

pub async fn status(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<P2pStatusResponse>> {
    Json(Data::with_request_id(crate::p2p::status(&state), req.0))
}

pub async fn info(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<Data<P2pInfoResponse>>, HttpError> {
    let info = crate::p2p::info(&state).ok_or_else(|| {
        HttpError::validation("P2P 还没就绪（relay/直连地址都没拿到）")
            .with_request_id(req.0.clone())
    })?;
    Ok(Json(Data::with_request_id(info, req.0)))
}

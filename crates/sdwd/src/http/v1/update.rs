use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_contract::dto::{UpdateApplyResponse, UpdateStatusResponse};
use sdw_contract::envelope::Data;

use crate::http::error::HttpError;
use crate::http::extractors::ReqId;
use crate::state::AppState;

pub async fn status(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<UpdateStatusResponse>> {
    Json(Data::with_request_id(state.update.status(), req.0))
}

pub async fn check(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<UpdateStatusResponse>> {
    Json(Data::with_request_id(state.update.check().await, req.0))
}

pub async fn apply(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<Data<UpdateApplyResponse>>, HttpError> {
    state
        .update
        .apply(false)
        .await
        .map(|result| Json(Data::with_request_id(result, req.0)))
        .map_err(|message| HttpError::validation(format!("更新失败：{message}")))
}

//! 内置 ComfyUI 工作流目录：只读，用于配置页选择和 `workflow_ref`。

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::Json;

use sdw_contract::dto::{
    ComfyWorkflowListResponse, ComfyWorkflowResponse, ComfyWorkflowSummaryResponse,
};
use sdw_contract::envelope::Data;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::ReqId;
use crate::state::AppState;

pub async fn list(
    State(_state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<ComfyWorkflowListResponse>> {
    let workflows = sdw_adapters::comfy_workflows::list()
        .into_iter()
        .map(|item| ComfyWorkflowSummaryResponse {
            id: item.id,
            size_bytes: item.size_bytes,
            source: item.source.to_string(),
        })
        .collect();
    Json(Data::with_request_id(
        ComfyWorkflowListResponse { workflows },
        req.0,
    ))
}

pub async fn get(
    State(_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<ComfyWorkflowResponse>>, HttpError> {
    let (workflow, source) = sdw_adapters::comfy_workflows::get(&id)
        .map_err(|error| from_app(sdw_app::error::AppError::not_found(error), &req.0))?;
    Ok(Json(Data::with_request_id(
        ComfyWorkflowResponse {
            id,
            source: source.to_string(),
            workflow,
        },
        req.0,
    )))
}

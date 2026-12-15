use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_contract::dto::{
    DiagnosticsResponse, HealthResponse, LogUploadRequest, LogUploadResponse, SyncActiveJob,
    SyncCounts, SyncJobCounts, SyncServerInfo, SyncSnapshotResponse,
};
use sdw_contract::envelope::Data;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::ReqId;
use crate::state::AppState;

pub async fn health(State(state): State<Arc<AppState>>, req: ReqId) -> Json<Data<HealthResponse>> {
    Json(Data::with_request_id(
        HealthResponse::ok(
            state.version,
            state.schema_version,
            state.uptime_ms(),
            state.started_at_ms,
        ),
        req.0,
    ))
}

pub async fn openapi() -> Json<serde_json::Value> {
    Json(sdw_contract::openapi::document())
}

pub async fn diagnostics(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<DiagnosticsResponse>> {
    Json(Data::with_request_id(
        crate::diagnostics::snapshot(&state),
        req.0,
    ))
}

/// 上传本机日志到分发机的日志收集服务（本机 `/srv/sdw-logs`）。
pub async fn upload_logs(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    Json(body): Json<LogUploadRequest>,
) -> Result<Json<Data<LogUploadResponse>>, HttpError> {
    let diagnostics = serde_json::to_value(crate::diagnostics::snapshot(&state)).ok();
    crate::log_upload::upload(&state.home, &body.note, diagnostics)
        .await
        .map(|result| Json(Data::with_request_id(result, req.0)))
        .map_err(|message| HttpError::validation(format!("日志上传失败：{message}")))
}

/// 客户端冷启动/重连快照：事件位置 + 计数 + 排队/运行中的作业。
pub async fn sync_snapshot(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<Data<SyncSnapshotResponse>>, HttpError> {
    let projects = state.projects.count().map_err(|e| from_app(e, &req.0))?;
    let assets = state
        .assets
        .count_visible()
        .map_err(|e| from_app(e, &req.0))?;
    let jobs = state.jobs.snapshot().map_err(|e| from_app(e, &req.0))?;
    let pending_costs = usize::from(state.costs.pending().await.is_some());
    let pending_tool_approvals = usize::from(state.agent.pending_tool_approval().await.is_some());

    Ok(Json(Data::with_request_id(
        SyncSnapshotResponse {
            epoch: state.events.epoch().to_string(),
            seq: state.events.current_seq(),
            server: SyncServerInfo {
                version: state.version.to_string(),
                schema_version: state.schema_version,
                uptime_ms: state.uptime_ms(),
                started_at_ms: state.started_at_ms,
            },
            counts: SyncCounts {
                projects,
                assets,
                jobs: SyncJobCounts {
                    queued: jobs.queued,
                    running: jobs.running,
                    succeeded: jobs.succeeded,
                    failed: jobs.failed,
                    cancelled: jobs.cancelled,
                    total: jobs.total,
                },
                pending_costs,
                pending_tool_approvals,
            },
            active_jobs: jobs
                .active
                .into_iter()
                .map(|job| SyncActiveJob {
                    id: job.id,
                    project_id: job.project_id,
                    kind: job.kind,
                    state: job.state,
                    attempt: job.attempt,
                    created_at: job.created_at,
                })
                .collect(),
            updated_at_ms: sdw_domain::time::now_ms(),
        },
        req.0,
    )))
}

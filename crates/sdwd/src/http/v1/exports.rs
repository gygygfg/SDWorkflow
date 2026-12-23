use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;

use sdw_contract::dto::{
    BatchExportItemResponse, BatchExportRequest, BatchExportResponse, BranchQuery,
    ExportCheckResponse, ExportIssueResponse, ExportResponse, ExportTimelineSummaryResponse,
    ExportUnreviewedResponse, JianYingExportResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::ProjectId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn create(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<BranchQuery>,
    req: ReqId,
) -> Result<(StatusCode, Json<Data<ExportResponse>>), HttpError> {
    let record = state
        .exports
        .create(project_id, query.branch_id)
        .map_err(|e| from_app(e, &req.0))?;
    let file_path = state.exports.file_path_for(&record);
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(to_response(record, file_path), req.0)),
    ))
}

pub async fn create_jianying(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<BranchQuery>,
    req: ReqId,
) -> Result<(StatusCode, Json<Data<JianYingExportResponse>>), HttpError> {
    let outcome = state
        .exports
        .create_jianying(project_id, query.branch_id)
        .map_err(|e| from_app(e, &req.0))?;
    let file_path = state.exports.file_path_for(&outcome.record);
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            JianYingExportResponse {
                export: to_response(outcome.record, file_path),
                draft_name: outcome.draft_name,
                draft_dir: outcome.draft_dir,
                duration_ms: outcome.duration_ms,
                clip_count: outcome.clip_count,
                warnings: outcome.warnings,
            },
            req.0,
        )),
    ))
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<List<ExportResponse>>, HttpError> {
    let records = state
        .exports
        .list(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let items = records
        .into_iter()
        .map(|record| {
            let file_path = state.exports.file_path_for(&record);
            to_response(record, file_path)
        })
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<ExportResponse>>, HttpError> {
    let record = state.exports.get(&id).map_err(|e| from_app(e, &req.0))?;
    let file_path = state.exports.file_path_for(&record);
    Ok(Json(Data::with_request_id(
        to_response(record, file_path),
        req.0,
    )))
}

pub async fn file(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let file = state.exports.file(&id).map_err(|e| from_app(e, &req.0))?;
    let (format, mime) = export_format(&file.record);
    let filename = format!("{}.{format}", file.record.id);
    let mut response = Response::new(Body::from(file.bytes));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok(response)
}

pub async fn check(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<BranchQuery>,
    req: ReqId,
) -> Result<Json<Data<ExportCheckResponse>>, HttpError> {
    let report = state
        .exports
        .check(project_id, query.branch_id)
        .map_err(|e| from_app(e, &req.0))?;
    let issues = |items: Vec<sdw_app::export::ExportIssue>| {
        items
            .into_iter()
            .map(|item| ExportIssueResponse {
                code: item.code,
                message: item.message,
                asset_id: item.asset_id,
            })
            .collect::<Vec<_>>()
    };
    Ok(Json(Data::with_request_id(
        ExportCheckResponse {
            project_id: report.project_id,
            ok: report.ok,
            blockers: issues(report.blockers),
            warnings: issues(report.warnings),
            unreviewed: report
                .unreviewed
                .into_iter()
                .map(|item| ExportUnreviewedResponse {
                    asset_id: item.asset_id,
                    review_state: item.review_state,
                })
                .collect(),
            timeline: report.timeline.map(|item| ExportTimelineSummaryResponse {
                fps: item.fps,
                width: item.width,
                height: item.height,
                duration_ms: item.duration_ms,
                video_clips: item.video_clips,
                overlay_clips: item.overlay_clips,
                audio_clips: item.audio_clips,
                subtitles: item.subtitles,
            }),
            ffmpeg: report.ffmpeg,
            subtitle_font: report.subtitle_font,
            export_dir: report.export_dir,
            export_total_bytes: report.export_total_bytes,
        },
        req.0,
    )))
}

pub async fn batch(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<BatchExportRequest>,
) -> Result<Json<Data<BatchExportResponse>>, HttpError> {
    let outcome = state
        .exports
        .create_batch(&body.project_ids)
        .map_err(|e| from_app(e, &req.0))?;
    let items = outcome
        .items
        .into_iter()
        .map(|item| BatchExportItemResponse {
            project_id: item.project_id,
            ok: item.export.is_some(),
            export: item.export.map(|record| {
                let file_path = state.exports.file_path_for(&record);
                to_response(record, file_path)
            }),
            error: item.error,
        })
        .collect();
    Ok(Json(Data::with_request_id(
        BatchExportResponse {
            items,
            ok_count: outcome.ok_count,
            failed_count: outcome.failed_count,
        },
        req.0,
    )))
}

fn export_format(record: &sdw_app::ports::ExportRecord) -> (&'static str, &'static str) {
    if record.rel_path.to_ascii_lowercase().ends_with(".zip") {
        ("zip", "application/zip")
    } else {
        ("mp4", "video/mp4")
    }
}

fn to_response(record: sdw_app::ports::ExportRecord, file_path: Option<String>) -> ExportResponse {
    let (format, _) = export_format(&record);
    let filename = format!("{}.{format}", record.id);
    ExportResponse {
        id: record.id,
        project_id: record.project_id,
        branch_id: record.branch_id,
        format: format.into(),
        filename,
        size_bytes: record.size_bytes,
        sha256: record.sha256,
        created_at: record.created_at,
        file_path,
    }
}

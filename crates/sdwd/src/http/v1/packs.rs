use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;

use sdw_contract::dto::projects::ProjectResponse;
use sdw_contract::dto::{PackImportQuery, PackImportResponse, PackResponse, PackVerifyResponse};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::ProjectId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiBytes, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

fn response(record: &sdw_app::ports::PackRecord, file_path: Option<String>) -> PackResponse {
    PackResponse {
        id: record.id.clone(),
        project_id: record.project_id,
        size_bytes: record.size_bytes,
        sha256: record.sha256.clone(),
        created_at: record.created_at,
        file_path,
    }
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<(StatusCode, Json<Data<PackResponse>>), HttpError> {
    let record = state
        .packs
        .create(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let file_path = state.packs.file_path_for(&record);
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(response(&record, file_path), req.0)),
    ))
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<List<PackResponse>>, HttpError> {
    let records = state
        .packs
        .list(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let items = records
        .iter()
        .map(|record| response(record, state.packs.file_path_for(record)))
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<PackResponse>>, HttpError> {
    let record = state.packs.get(&id).map_err(|e| from_app(e, &req.0))?;
    let file_path = state.packs.file_path_for(&record);
    Ok(Json(Data::with_request_id(
        response(&record, file_path),
        req.0,
    )))
}

pub async fn file(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let file = state.packs.file(&id).map_err(|e| from_app(e, &req.0))?;
    let filename = format!("{}.sdwpack", file.record.id);
    let mut response = Response::new(Body::from(file.bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok(response)
}

pub async fn verify(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<PackVerifyResponse>>, HttpError> {
    let report = state.packs.verify(&id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        PackVerifyResponse {
            pack_id: report.pack_id,
            ok: report.ok,
            sha256_ok: report.sha256_ok,
            schema_version: report.schema_version,
            asset_count: report.asset_count,
            missing: report.missing,
            hash_mismatch: report.hash_mismatch,
            size_mismatch: report.size_mismatch,
            unlisted: report.unlisted,
            timeline_present: report.timeline_present,
            branch_count: report.branch_count,
            issues: report.issues,
        },
        req.0,
    )))
}

/// 导入 `.sdwpack`：请求体是 zip 字节，`name`/`root_path` 走查询参数。
pub async fn import(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<PackImportQuery>,
    req: ReqId,
    ApiBytes(bytes): ApiBytes,
) -> Result<(StatusCode, Json<Data<PackImportResponse>>), HttpError> {
    let root_path = query
        .root_path
        .filter(|path| !path.trim().is_empty())
        .unwrap_or_else(|| state.home.join("projects").to_string_lossy().into_owned());
    let outcome = state
        .packs
        .import(&bytes, query.name.as_deref(), &root_path)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            PackImportResponse {
                pack: response(&outcome.record, state.packs.file_path_for(&outcome.record)),
                project: ProjectResponse::from(outcome.project),
                source_project_id: outcome.source_project_id,
                source_project_name: outcome.source_project_name,
                schema_version: outcome.schema_version,
                assets_imported: outcome.assets_imported,
                assets_deduplicated: outcome.assets_deduplicated,
                timeline_imported: outcome.timeline_imported,
            },
            req.0,
        )),
    ))
}

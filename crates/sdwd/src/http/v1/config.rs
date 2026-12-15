use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    ConfigQuery, ConfigResponse, ConfigVersionResponse, ResolvedConfigResponse, SetConfigRequest,
};
use sdw_contract::envelope::{Data, List};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, ReqId};
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    ApiQuery(query): ApiQuery<ConfigQuery>,
    req: ReqId,
) -> Result<Json<List<ConfigResponse>>, HttpError> {
    let items = state
        .config
        .list(kind, query.resolved_scope(), query.project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let responses = items.iter().map(ConfigResponse::from).collect();
    Ok(Json(List::new(responses, None).with_request_id(req.0)))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path((kind, name)): Path<(String, String)>,
    ApiQuery(query): ApiQuery<ConfigQuery>,
    req: ReqId,
) -> Result<Json<Data<ConfigResponse>>, HttpError> {
    let item = state
        .config
        .get(kind, name, query.resolved_scope(), query.project_id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        ConfigResponse::from(item),
        req.0,
    )))
}

pub async fn set(
    State(state): State<Arc<AppState>>,
    Path((kind, name)): Path<(String, String)>,
    ApiQuery(query): ApiQuery<ConfigQuery>,
    req: ReqId,
    ApiJson(body): ApiJson<SetConfigRequest>,
) -> Result<Json<Data<ConfigResponse>>, HttpError> {
    let item = state
        .config
        .set(
            kind,
            name,
            query.resolved_scope(),
            query.project_id,
            body.value,
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        ConfigResponse::from(item),
        req.0,
    )))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    Path((kind, name)): Path<(String, String)>,
    ApiQuery(query): ApiQuery<ConfigQuery>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state
        .config
        .delete(kind, name, query.resolved_scope(), query.project_id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn versions(
    State(state): State<Arc<AppState>>,
    Path((kind, name)): Path<(String, String)>,
    ApiQuery(query): ApiQuery<ConfigQuery>,
    req: ReqId,
) -> Result<Json<List<ConfigVersionResponse>>, HttpError> {
    let versions = state
        .config
        .versions(kind, name, query.resolved_scope(), query.project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let responses = versions.iter().map(ConfigVersionResponse::from).collect();
    Ok(Json(List::new(responses, None).with_request_id(req.0)))
}

pub async fn resolve(
    State(state): State<Arc<AppState>>,
    Path((kind, name)): Path<(String, String)>,
    ApiQuery(query): ApiQuery<ConfigQuery>,
    req: ReqId,
) -> Result<Json<Data<ResolvedConfigResponse>>, HttpError> {
    let resolved = state
        .config
        .resolve(kind.clone(), name.clone(), query.project_id)
        .map_err(|e| from_app(e, &req.0))?
        .ok_or_else(|| {
            from_app(
                sdw_app::AppError::not_found(format!("配置 {kind}/{name} 不存在")),
                &req.0,
            )
        })?;
    Ok(Json(Data::with_request_id(
        ResolvedConfigResponse {
            value: resolved.value,
            sources: resolved.sources.into_iter().map(str::to_string).collect(),
        },
        req.0,
    )))
}

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;

use sdw_app::ports::AssetFilter;
use sdw_contract::dto::{
    AddAssetLabelRequest, AssetLabelResponse, AssetResponse, PurgeAssetRequest,
    RemoveAssetLabelRequest, SearchAssetsQuery, ThumbQuery, UploadAssetQuery, VideoShotResponse,
    VideoShotsResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_contract::pagination::PageQuery;
use sdw_domain::ids::{AssetId, ProjectId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiBytes, ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn list_for_project(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<PageQuery>,
    req: ReqId,
) -> Result<Json<List<AssetResponse>>, HttpError> {
    let page = state
        .assets
        .list_by_project(project_id, query.limit() as usize, query.cursor())
        .map_err(|e| from_app(e, &req.0))?;
    let items = page.items.into_iter().map(AssetResponse::from).collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn search(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<SearchAssetsQuery>,
    req: ReqId,
) -> Result<Json<List<AssetResponse>>, HttpError> {
    let filter = AssetFilter {
        query: query.q.clone(),
        kind: query.kind,
        review_state: query.review_state,
        quality: query.quality,
        media_state: query.media_state,
        trashed: query.trashed,
    };
    let page = state
        .assets
        .search(
            project_id,
            filter,
            query.page_limit() as usize,
            query.page_cursor(),
        )
        .map_err(|e| from_app(e, &req.0))?;
    let items = page.items.into_iter().map(AssetResponse::from).collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn get_asset(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<AssetResponse>>, HttpError> {
    let asset = state.assets.get(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        AssetResponse::from(asset),
        req.0,
    )))
}

pub async fn shots(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<VideoShotsResponse>>, HttpError> {
    let result = state.analysis.shots(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        VideoShotsResponse {
            asset_id: result.asset_id,
            duration_s: result.duration_s,
            shots: result
                .shots
                .into_iter()
                .map(|shot| VideoShotResponse {
                    start_s: shot.start_s,
                    end_s: shot.end_s,
                })
                .collect(),
        },
        req.0,
    )))
}

pub async fn file(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let file = state.assets.file(id).map_err(|e| from_app(e, &req.0))?;
    let mut response = Response::new(Body::from(file.bytes));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(file.mime));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(response)
}

pub async fn thumb(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    ApiQuery(query): ApiQuery<ThumbQuery>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let thumb = state
        .assets
        .thumb(id, query.w.unwrap_or(320))
        .map_err(|e| from_app(e, &req.0))?;
    let mut response = Response::new(Body::from(thumb.bytes));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(thumb.mime));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    Ok(response)
}

pub async fn labels(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<List<AssetLabelResponse>>, HttpError> {
    let labels = state.assets.labels(id).map_err(|e| from_app(e, &req.0))?;
    let items = labels.iter().map(AssetLabelResponse::from).collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn add_label(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
    ApiJson(body): ApiJson<AddAssetLabelRequest>,
) -> Result<Json<Data<AssetLabelResponse>>, HttpError> {
    let label = state
        .assets
        .add_label(
            id,
            body.key,
            body.value,
            body.source.unwrap_or_else(|| "user".into()),
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        AssetLabelResponse::from(&label),
        req.0,
    )))
}

pub async fn remove_label(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
    ApiJson(body): ApiJson<RemoveAssetLabelRequest>,
) -> Result<StatusCode, HttpError> {
    state
        .assets
        .remove_label(id, &body.key, &body.value)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn upload(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiQuery(query): ApiQuery<UploadAssetQuery>,
    ApiBytes(bytes): ApiBytes,
) -> Result<(StatusCode, Json<Data<AssetResponse>>), HttpError> {
    let outcome = state
        .assets
        .import(project_id, &query.filename, &bytes)
        .map_err(|e| from_app(e, &req.0))?;
    let status = if outcome.deduplicated {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        Json(Data::with_request_id(
            AssetResponse::from(outcome.asset),
            req.0,
        )),
    ))
}

pub async fn trash(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<AssetResponse>>, HttpError> {
    let asset = state.assets.trash(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        AssetResponse::from(asset),
        req.0,
    )))
}

pub async fn restore(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<AssetResponse>>, HttpError> {
    let asset = state.assets.restore(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        AssetResponse::from(asset),
        req.0,
    )))
}

pub async fn purge(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
    ApiJson(body): ApiJson<PurgeAssetRequest>,
) -> Result<StatusCode, HttpError> {
    state
        .assets
        .purge(id, body.confirm)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

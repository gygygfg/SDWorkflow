use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;

use sdw_app::ports::{AssetFilter, ShotMotionEvidence, ShotMotionHint};
use sdw_contract::dto::{
    AssetLabelResponse, AssetResponse, PurgeAssetRequest, SearchAssetsQuery, ThumbQuery,
    UploadAssetQuery, VideoMotionHintResponse, VideoShotEvidenceResponse, VideoShotResponse,
    VideoShotsResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_contract::pagination::PageQuery;
use sdw_domain::asset::{Asset, ReviewState};
use sdw_domain::ids::{AssetId, ProjectId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiBytes, ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub(super) fn asset_response(
    state: &AppState,
    asset: &Asset,
) -> Result<AssetResponse, sdw_app::AppError> {
    let mut response = AssetResponse::from(asset);
    response.ai_review = state.assets.ai_review_status(asset.id)?;
    Ok(response)
}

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
    let mut items = Vec::with_capacity(page.items.len());
    for asset in &page.items {
        items.push(asset_response(&state, asset).map_err(|e| from_app(e, &req.0))?);
    }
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
    let mut items = Vec::with_capacity(page.items.len());
    for asset in &page.items {
        items.push(asset_response(&state, asset).map_err(|e| from_app(e, &req.0))?);
    }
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
    let response = asset_response(&state, &asset).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(response, req.0)))
}

pub async fn versions(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<List<AssetResponse>>, HttpError> {
    let versions = state.assets.versions(id).map_err(|e| from_app(e, &req.0))?;
    let mut items = Vec::with_capacity(versions.len());
    for asset in &versions {
        items.push(asset_response(&state, asset).map_err(|e| from_app(e, &req.0))?);
    }
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn shots(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<VideoShotsResponse>>, HttpError> {
    let result = state.analysis.shots(id).map_err(|e| from_app(e, &req.0))?;
    let evidence_error = result.evidence_error;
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
                    evidence: shot.evidence.map(video_shot_evidence_response),
                })
                .collect(),
            evidence_error,
        },
        req.0,
    )))
}

fn video_shot_evidence_response(evidence: ShotMotionEvidence) -> VideoShotEvidenceResponse {
    VideoShotEvidenceResponse {
        sampled_frames: evidence.sampled_frames,
        sample_interval_s: evidence.sample_interval_s,
        mean_luma: evidence.mean_luma,
        mean_frame_diff: evidence.mean_frame_diff,
        changed_pixel_ratio: evidence.changed_pixel_ratio,
        freeze_ratio: evidence.freeze_ratio,
        global_shift_x_pct_per_s: evidence.global_shift_x_pct_per_s,
        global_shift_y_pct_per_s: evidence.global_shift_y_pct_per_s,
        motion_hint: match evidence.motion_hint {
            ShotMotionHint::InsufficientSamples => VideoMotionHintResponse::InsufficientSamples,
            ShotMotionHint::Frozen => VideoMotionHintResponse::Frozen,
            ShotMotionHint::GlobalShift => VideoMotionHintResponse::GlobalShift,
            ShotMotionHint::Moving => VideoMotionHintResponse::Moving,
        },
    }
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

pub async fn upload(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiQuery(query): ApiQuery<UploadAssetQuery>,
    ApiBytes(bytes): ApiBytes,
) -> Result<(StatusCode, Json<Data<AssetResponse>>), HttpError> {
    let manual = query.manual.unwrap_or(true);
    let auto_approve = manual
        && state
            .config
            .resolve("review", "manual_import", Some(project_id))
            .map_err(|e| from_app(e, &req.0))?
            .and_then(|config| config.value.get("auto_approve").and_then(|v| v.as_bool()))
            .unwrap_or(false);
    let mut outcome = state
        .assets
        .import_with_auto_check(project_id, &query.filename, &bytes, !auto_approve)
        .map_err(|e| from_app(e, &req.0))?;
    if auto_approve && outcome.asset.review_state == ReviewState::Pending {
        let (asset, _) = state
            .reviews
            .auto_approve(outcome.asset.id)
            .map_err(|e| from_app(e, &req.0))?;
        outcome.asset = asset;
    }
    let status = if outcome.deduplicated {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    let response = asset_response(&state, &outcome.asset).map_err(|e| from_app(e, &req.0))?;
    Ok((status, Json(Data::with_request_id(response, req.0))))
}

pub async fn trash(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<AssetResponse>>, HttpError> {
    let asset = state.assets.trash(id).map_err(|e| from_app(e, &req.0))?;
    let response = asset_response(&state, &asset).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(response, req.0)))
}

pub async fn restore(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<AssetResponse>>, HttpError> {
    let asset = state.assets.restore(id).map_err(|e| from_app(e, &req.0))?;
    let response = asset_response(&state, &asset).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(response, req.0)))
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

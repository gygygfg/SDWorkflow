//! 3D 白模场景的读写。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    AssetResponse, BlockoutResponse, BlockoutSaveRequest, BlockoutScene, BlockoutVideoRequest,
    BlockoutVideoResponse,
};
use sdw_contract::envelope::Data;
use sdw_domain::ids::ProjectId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, IdPath, ReqId};
use crate::state::AppState;

pub async fn get(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<Data<BlockoutResponse>>, HttpError> {
    let snapshot = state
        .blockout
        .get(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        match snapshot {
            Some(snapshot) => BlockoutResponse {
                revision: snapshot.revision,
                scene: Some(snapshot.scene),
                exists: true,
                updated_at: snapshot.updated_at,
                template: BlockoutScene::template(),
            },
            None => BlockoutResponse {
                revision: 0,
                scene: None,
                exists: false,
                updated_at: None,
                template: BlockoutScene::template(),
            },
        },
        req.0,
    )))
}

pub async fn save(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<BlockoutSaveRequest>,
) -> Result<Json<Data<BlockoutResponse>>, HttpError> {
    let snapshot = state
        .blockout
        .save(project_id, body.expected_revision, body.scene)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        BlockoutResponse {
            revision: snapshot.revision,
            scene: Some(snapshot.scene),
            exists: true,
            updated_at: snapshot.updated_at,
            template: BlockoutScene::template(),
        },
        req.0,
    )))
}

/// 白模运镜序列 → MP4：帧按顺序等比采样，合成结果作为视频素材入库。
pub async fn compose_video(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<BlockoutVideoRequest>,
) -> Result<(StatusCode, Json<Data<BlockoutVideoResponse>>), HttpError> {
    let channel = body.channel.as_deref().unwrap_or("rgb");
    let outcome = state
        .exports
        .compose_sequence_video(
            project_id,
            &body.frame_asset_ids,
            body.fps,
            body.width,
            body.height,
            channel,
            body.revision,
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            BlockoutVideoResponse {
                asset: AssetResponse::from(&outcome.asset),
                fps: outcome.fps,
                frames: outcome.frames,
                duration_ms: outcome.duration_ms,
                deduplicated: outcome.deduplicated,
            },
            req.0,
        )),
    ))
}

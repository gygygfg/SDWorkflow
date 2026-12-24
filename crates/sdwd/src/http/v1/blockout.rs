//! 3D 白模场景的读写。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_app::error::AppError;
use sdw_contract::dto::{
    AssetResponse, BlockoutFrameQuery, BlockoutResponse, BlockoutSaveRequest, BlockoutScene,
    BlockoutVideoRequest, BlockoutVideoResponse,
};
use sdw_contract::envelope::Data;
use sdw_domain::ids::ProjectId;
use sdw_domain::DomainError;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiBytes, ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

use super::assets::asset_response;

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

/// 白模帧由前端 WebGL 渲染，标签参数只接受结构化帧字段，并由后端生成标签。
pub async fn upload_frame(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<BlockoutFrameQuery>,
    req: ReqId,
    ApiBytes(bytes): ApiBytes,
) -> Result<(StatusCode, Json<Data<AssetResponse>>), HttpError> {
    let labels = blockout_frame_labels(&query).map_err(|e| from_app(e, &req.0))?;
    let outcome = state
        .assets
        .import(project_id, &query.filename, &bytes)
        .map_err(|e| from_app(e, &req.0))?;
    state
        .assets
        .add_system_labels(outcome.asset.id, "blockout", &labels)
        .map_err(|e| from_app(e, &req.0))?;
    let status = if outcome.deduplicated {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    let asset = asset_response(&state, &outcome.asset).map_err(|e| from_app(e, &req.0))?;
    Ok((status, Json(Data::with_request_id(asset, req.0))))
}

fn blockout_frame_labels(query: &BlockoutFrameQuery) -> Result<Vec<(String, String)>, AppError> {
    let mode = query.mode.as_str();
    if !matches!(mode, "current" | "keys" | "sequence") {
        return Err(AppError::Domain(DomainError::validation(
            "白模出图模式必须是 current、keys 或 sequence",
        )));
    }
    let channel = query.channel.as_deref().unwrap_or("rgb");
    if !matches!(channel, "rgb" | "depth" | "normal") {
        return Err(AppError::Domain(DomainError::validation(
            "白模出图通道必须是 rgb、depth 或 normal",
        )));
    }
    if query.revision.is_some_and(|revision| revision < 0) {
        return Err(AppError::Domain(DomainError::validation(
            "白模 revision 不能为负数",
        )));
    }

    let mut labels = vec![
        ("origin".to_string(), "blockout".to_string()),
        ("blockout_channel".to_string(), channel.to_string()),
    ];
    if let Some(revision) = query.revision.filter(|revision| *revision > 0) {
        labels.push(("blockout_revision".to_string(), revision.to_string()));
    }
    if mode == "current" {
        return Ok(labels);
    }
    let index = query.index.ok_or_else(|| {
        AppError::Domain(DomainError::validation(
            "白模关键帧或序列出图必须提供 index",
        ))
    })?;
    labels.push((
        "blockout_anim".to_string(),
        if mode == "keys" { "key" } else { "sequence" }.to_string(),
    ));
    labels.push((
        if mode == "keys" {
            "blockout_key_index".to_string()
        } else {
            "blockout_frame_index".to_string()
        },
        index.to_string(),
    ));
    if let Some(time_ms) = query.time_ms {
        labels.push(("blockout_time_ms".to_string(), time_ms.to_string()));
    }
    Ok(labels)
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
    let asset = asset_response(&state, &outcome.asset).map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            BlockoutVideoResponse {
                asset,
                fps: outcome.fps,
                frames: outcome.frames,
                duration_ms: outcome.duration_ms,
                deduplicated: outcome.deduplicated,
            },
            req.0,
        )),
    ))
}

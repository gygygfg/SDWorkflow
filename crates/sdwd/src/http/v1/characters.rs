//! 角色卡 CRUD（项目级；删除是用户操作，不暴露给 Agent）。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{CharacterCard, CharacterInput};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::{CharacterId, ProjectId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, IdPath, ReqId};
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<List<CharacterCard>>, HttpError> {
    let cards = state
        .characters
        .list(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(List::new(cards, None).with_request_id(req.0)))
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<CharacterInput>,
) -> Result<(StatusCode, Json<Data<CharacterCard>>), HttpError> {
    let card = state
        .characters
        .create(project_id, body)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(card, req.0)),
    ))
}

pub async fn update(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<CharacterId>,
    req: ReqId,
    ApiJson(body): ApiJson<CharacterInput>,
) -> Result<Json<Data<CharacterCard>>, HttpError> {
    let card = state
        .characters
        .update(id, body)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(card, req.0)))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<CharacterId>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state
        .characters
        .delete(id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

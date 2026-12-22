//! 角色卡 CRUD（全局/工程；删除是用户操作，不暴露给 Agent）。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;

use sdw_app::builtin_assets;
use sdw_contract::dto::{
    CharacterCardResponse, CharacterInput, CopyResourceRequest, CreateCharacterRequest,
    ListCharactersQuery,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::{CharacterId, ProjectId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::http::v1::card_redraw;
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<List<CharacterCardResponse>>, HttpError> {
    let cards = state
        .characters
        .list(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let items = cards.into_iter().map(CharacterCardResponse::from).collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn list_library(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ListCharactersQuery>,
    req: ReqId,
) -> Result<Json<List<CharacterCardResponse>>, HttpError> {
    let cards = state
        .characters
        .list_library(query.scope, query.project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let items = cards
        .into_iter()
        .map(|card| {
            let builtin = state.characters.is_builtin(card.id);
            let has_thumbnail =
                builtin && builtin_assets::character_thumbnail_path(&card.id.to_string()).is_some();
            let mut response = CharacterCardResponse::from_with_builtin(card, builtin);
            response.has_thumbnail = has_thumbnail;
            response
        })
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn thumbnail(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<CharacterId>,
    req: ReqId,
) -> Result<Response, HttpError> {
    state
        .characters
        .get(id)
        .map_err(|error| from_app(error, &req.0))?;
    let path = builtin_assets::character_thumbnail_path(&id.to_string()).ok_or_else(|| {
        HttpError::not_found("该角色卡没有内置真实缩略图").with_request_id(&req.0)
    })?;
    let bytes = std::fs::read(&path)
        .map_err(|error| HttpError::internal(format!("{}: {error}", path.display())))?;
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(sdw_app::style_assets::mime_for(&path)),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    Ok(response)
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<CharacterInput>,
) -> Result<(StatusCode, Json<Data<CharacterCardResponse>>), HttpError> {
    let card = state
        .characters
        .create(project_id, body)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            CharacterCardResponse::from(card),
            req.0,
        )),
    ))
}

pub async fn create_library(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateCharacterRequest>,
) -> Result<(StatusCode, Json<Data<CharacterCardResponse>>), HttpError> {
    let card = state
        .characters
        .create_scoped(body.scope, body.project_id, body.card)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            CharacterCardResponse::from(card),
            req.0,
        )),
    ))
}

pub async fn update(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<CharacterId>,
    req: ReqId,
    ApiJson(body): ApiJson<CharacterInput>,
) -> Result<Json<Data<CharacterCardResponse>>, HttpError> {
    let had_thumbnail = state
        .characters
        .get(id)
        .map(|card| card_redraw::character_has_thumbnail(&card))
        .unwrap_or(false);
    let card = state
        .characters
        .update(id, body)
        .map_err(|e| from_app(e, &req.0))?;
    if had_thumbnail {
        if let Err(error) = card_redraw::request_character_redraw(&state, &card) {
            crate::logging::log(
                crate::logging::Level::Warn,
                "card_redraw_enqueue_failed",
                serde_json::json!({
                    "kind": "character",
                    "id": card.id.to_string(),
                    "error": error.to_string(),
                }),
            );
        }
    }
    Ok(Json(Data::with_request_id(
        CharacterCardResponse::from(card),
        req.0,
    )))
}

pub async fn copy(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<CharacterId>,
    req: ReqId,
    ApiJson(body): ApiJson<CopyResourceRequest>,
) -> Result<(StatusCode, Json<Data<CharacterCardResponse>>), HttpError> {
    let card = state
        .characters
        .copy_to_project(id, body.project_id, body.name)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            CharacterCardResponse::from(card),
            req.0,
        )),
    ))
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

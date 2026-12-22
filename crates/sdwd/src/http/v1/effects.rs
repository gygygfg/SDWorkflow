//! 特效模板：内置全局只读 + 自定义全局/工程 CRUD。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    CopyResourceRequest, CreateEffectTemplateRequest, EffectTemplateInput, EffectTemplateResponse,
    ListResourcesQuery,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::library::{EffectTemplate, ResourceScope};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ListResourcesQuery>,
    req: ReqId,
) -> Result<Json<List<EffectTemplateResponse>>, HttpError> {
    let items = state
        .cards
        .list_effects(query.scope, query.project_id)
        .map_err(|error| from_app(error, &req.0))?
        .into_iter()
        .map(|(effect, builtin)| EffectTemplateResponse::from_with_builtin(effect, builtin))
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
) -> Result<Json<Data<EffectTemplateResponse>>, HttpError> {
    let (effect, builtin) = state
        .cards
        .get_effect(&id)
        .map_err(|error| from_app(error, &req.0))?
        .ok_or_else(|| {
            HttpError::not_found(format!("特效模板 {id} 不存在")).with_request_id(&req.0)
        })?;
    Ok(Json(Data::with_request_id(
        EffectTemplateResponse::from_with_builtin(effect, builtin),
        req.0,
    )))
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateEffectTemplateRequest>,
) -> Result<(StatusCode, Json<Data<EffectTemplateResponse>>), HttpError> {
    let effect = state
        .cards
        .create_effect(
            body.scope,
            body.project_id,
            effect_from_input(body.card, None),
        )
        .map_err(|error| from_app(error, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            EffectTemplateResponse::from_with_builtin(effect, false),
            req.0,
        )),
    ))
}

pub async fn update(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
    ApiJson(body): ApiJson<EffectTemplateInput>,
) -> Result<Json<Data<EffectTemplateResponse>>, HttpError> {
    let effect = state
        .cards
        .update_effect(&id, effect_from_input(body, Some(id.clone())))
        .map_err(|error| from_app(error, &req.0))?;
    Ok(Json(Data::with_request_id(
        EffectTemplateResponse::from_with_builtin(effect, false),
        req.0,
    )))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    let deleted = state
        .cards
        .delete_effect(&id)
        .map_err(|error| from_app(error, &req.0))?;
    if !deleted {
        return Err(HttpError::not_found(format!("特效模板 {id} 不存在")).with_request_id(&req.0));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn copy(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
    ApiJson(body): ApiJson<CopyResourceRequest>,
) -> Result<(StatusCode, Json<Data<EffectTemplateResponse>>), HttpError> {
    let effect = state
        .cards
        .copy_effect_to_project(&id, body.project_id, body.name)
        .map_err(|error| from_app(error, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            EffectTemplateResponse::from_with_builtin(effect, false),
            req.0,
        )),
    ))
}

fn effect_from_input(input: EffectTemplateInput, forced_id: Option<String>) -> EffectTemplate {
    EffectTemplate {
        id: forced_id.or(input.id).unwrap_or_default(),
        name: input.name,
        category: input.category,
        summary: input.summary,
        prompt: input.prompt,
        negative: input.negative,
        tags: input.tags,
        params: if input.params.is_null() {
            serde_json::json!({})
        } else {
            input.params
        },
        scope: ResourceScope::Global,
        project_id: None,
        created_at: 0,
        updated_at: 0,
    }
}

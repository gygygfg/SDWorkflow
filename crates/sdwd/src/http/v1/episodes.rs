use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_app::episode::{EpisodePatch, NewEpisode};
use sdw_contract::dto::{CreateEpisodeRequest, EpisodeResponse, UpdateEpisodeRequest};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::{EpisodeId, ProjectId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, IdPath, ReqId};
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<List<EpisodeResponse>>, HttpError> {
    let items = state
        .episodes
        .list(project_id)
        .map_err(|error| from_app(error, &req.0))?
        .into_iter()
        .map(EpisodeResponse::from)
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateEpisodeRequest>,
) -> Result<(StatusCode, Json<Data<EpisodeResponse>>), HttpError> {
    let episode = state
        .episodes
        .create(NewEpisode {
            project_id,
            number: body.number,
            title: body.title,
            summary: body.summary,
            status: body.status,
        })
        .map_err(|error| from_app(error, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(EpisodeResponse::from(episode), req.0)),
    ))
}

pub async fn update(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<EpisodeId>,
    req: ReqId,
    ApiJson(body): ApiJson<UpdateEpisodeRequest>,
) -> Result<Json<Data<EpisodeResponse>>, HttpError> {
    let episode = state
        .episodes
        .update(
            id,
            EpisodePatch {
                number: body.number,
                title: body.title,
                summary: body.summary,
                status: body.status,
            },
        )
        .map_err(|error| from_app(error, &req.0))?;
    Ok(Json(Data::with_request_id(
        EpisodeResponse::from(episode),
        req.0,
    )))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<EpisodeId>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state
        .episodes
        .delete(id)
        .map_err(|error| from_app(error, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

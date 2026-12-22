use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{CreateProjectRequest, ProjectResponse, UpdateProjectRequest};
use sdw_contract::envelope::{Data, List};
use sdw_contract::pagination::PageQuery;
use sdw_domain::ids::ProjectId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<PageQuery>,
    req: ReqId,
) -> Result<Json<List<ProjectResponse>>, HttpError> {
    let page = state
        .projects
        .list(query.limit() as usize, query.cursor())
        .map_err(|e| from_app(e, &req.0))?;
    let items = page.items.into_iter().map(ProjectResponse::from).collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateProjectRequest>,
) -> Result<(StatusCode, Json<Data<ProjectResponse>>), HttpError> {
    let project = state
        .projects
        .create_with_creative(
            sdw_app::project::NewProject {
                name: body.name,
                root_path: body.root_path.unwrap_or_default(),
            },
            body.creative,
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(ProjectResponse::from(project), req.0)),
    ))
}

pub async fn get_project(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<Data<ProjectResponse>>, HttpError> {
    let project = state.projects.get(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        ProjectResponse::from(project),
        req.0,
    )))
}

pub async fn update(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<UpdateProjectRequest>,
) -> Result<Json<Data<ProjectResponse>>, HttpError> {
    let project = state
        .projects
        .update(
            id,
            sdw_app::project::UpdateProject {
                name: body.name,
                status: body.status,
                creative: body.creative,
            },
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        ProjectResponse::from(project),
        req.0,
    )))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state.projects.delete(id).map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

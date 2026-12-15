use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    BranchAssetsResponse, BranchQuery, BranchResponse, CreateBranchRequest, SetCurrentBranchRequest,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::ProjectId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<List<BranchResponse>>, HttpError> {
    let branches = state
        .branches
        .list(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    let items = branches.into_iter().map(BranchResponse::from).collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn assets(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<BranchQuery>,
    req: ReqId,
) -> Result<Json<Data<BranchAssetsResponse>>, HttpError> {
    let (branch, current, others) = state
        .branches
        .asset_scope(project_id, query.branch_id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        BranchAssetsResponse {
            branch_id: branch.id,
            current,
            others,
        },
        req.0,
    )))
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateBranchRequest>,
) -> Result<(StatusCode, Json<Data<BranchResponse>>), HttpError> {
    let copy_timeline = body.copy_timeline();
    let branch = state
        .branches
        .create(
            project_id,
            sdw_app::branch::NewBranch {
                name: body.name,
                parent_branch_id: body.parent_branch_id,
                color: body.color,
                copy_timeline,
            },
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(BranchResponse::from(branch), req.0)),
    ))
}

pub async fn set_current(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<SetCurrentBranchRequest>,
) -> Result<Json<Data<BranchResponse>>, HttpError> {
    let branch = state
        .branches
        .set_current(project_id, body.branch_id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        BranchResponse::from(branch),
        req.0,
    )))
}

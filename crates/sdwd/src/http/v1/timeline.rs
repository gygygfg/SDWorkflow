use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_contract::dto::{BranchQuery, SaveTimelineRequest, TimelineResponse};
use sdw_contract::envelope::Data;
use sdw_domain::ids::ProjectId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn get(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<BranchQuery>,
    req: ReqId,
) -> Result<Json<Data<TimelineResponse>>, HttpError> {
    let record = match query.branch_id {
        Some(branch_id) => state.timeline.get_branch(project_id, branch_id),
        None => state.timeline.get(project_id),
    }
    .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(to_response(record), req.0)))
}

pub async fn save(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<BranchQuery>,
    req: ReqId,
    ApiJson(body): ApiJson<SaveTimelineRequest>,
) -> Result<Json<Data<TimelineResponse>>, HttpError> {
    let record = match query.branch_id {
        Some(branch_id) => {
            state
                .timeline
                .save_branch(project_id, branch_id, body.doc, body.expected_revision)
        }
        None => state
            .timeline
            .save(project_id, body.doc, body.expected_revision),
    }
    .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(to_response(record), req.0)))
}

fn to_response(record: sdw_app::ports::TimelineRecord) -> TimelineResponse {
    TimelineResponse {
        project_id: record.project_id,
        branch_id: record.branch_id,
        doc: record.doc,
        revision: record.revision,
        updated_at: record.updated_at,
    }
}

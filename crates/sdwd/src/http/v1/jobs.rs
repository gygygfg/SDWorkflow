use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    ApplyAsrRequest, BatchCancelJobItemResponse, BatchCancelJobsRequest, BatchCancelJobsResponse,
    CompleteJobRequest, CreateJobRequest, DeleteJobQuery, FailJobRequest, JobResponse,
    ListJobsQuery, RetryJobRequest, TimelineResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::JobId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ListJobsQuery>,
    req: ReqId,
) -> Result<Json<List<JobResponse>>, HttpError> {
    let page = state
        .jobs
        .list(
            query.project_id,
            query.page().limit() as usize,
            query.page().cursor(),
        )
        .map_err(|e| from_app(e, &req.0))?;
    let items = page.items.into_iter().map(JobResponse::from).collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateJobRequest>,
) -> Result<(StatusCode, Json<Data<JobResponse>>), HttpError> {
    let job = state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: body.project_id,
            kind: body.kind,
            input: body.input,
        })
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(JobResponse::from(job), req.0)),
    ))
}

pub async fn get_job(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    req: ReqId,
) -> Result<Json<Data<JobResponse>>, HttpError> {
    let job = state.jobs.get(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(JobResponse::from(job), req.0)))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    ApiQuery(query): ApiQuery<DeleteJobQuery>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state
        .jobs
        .delete(id, query.confirm)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn claim(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    req: ReqId,
) -> Result<Json<Data<JobResponse>>, HttpError> {
    let job = state.jobs.claim(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(JobResponse::from(job), req.0)))
}

pub async fn complete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    req: ReqId,
    ApiJson(body): ApiJson<CompleteJobRequest>,
) -> Result<Json<Data<JobResponse>>, HttpError> {
    let job = state
        .jobs
        .complete(id, body.output)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(JobResponse::from(job), req.0)))
}

pub async fn fail(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    req: ReqId,
    ApiJson(body): ApiJson<FailJobRequest>,
) -> Result<Json<Data<JobResponse>>, HttpError> {
    let job = state
        .jobs
        .fail(id, body.error)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(JobResponse::from(job), req.0)))
}

pub async fn retry(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    req: ReqId,
    ApiJson(body): ApiJson<RetryJobRequest>,
) -> Result<(StatusCode, Json<Data<JobResponse>>), HttpError> {
    let job = state
        .jobs
        .retry(id, body.input)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(JobResponse::from(job), req.0)),
    ))
}

pub async fn apply_asr(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    req: ReqId,
    ApiJson(body): ApiJson<ApplyAsrRequest>,
) -> Result<Json<Data<TimelineResponse>>, HttpError> {
    let mode = sdw_app::asr::AsrApplyMode::parse(body.mode.as_deref().unwrap_or("replace"))
        .map_err(|e| from_app(e, &req.0))?;
    let record = state
        .asr
        .apply(id, body.expected_revision, mode)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        TimelineResponse {
            project_id: record.project_id,
            branch_id: record.branch_id,
            doc: record.doc,
            revision: record.revision,
            updated_at: record.updated_at,
        },
        req.0,
    )))
}

pub async fn cancel(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<JobId>,
    req: ReqId,
) -> Result<Json<Data<JobResponse>>, HttpError> {
    let job = state.jobs.cancel(id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(JobResponse::from(job), req.0)))
}

pub async fn batch_cancel(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<BatchCancelJobsRequest>,
) -> Result<Json<Data<BatchCancelJobsResponse>>, HttpError> {
    let outcome = state
        .jobs
        .cancel_many(&body.job_ids)
        .map_err(|e| from_app(e, &req.0))?;
    let items = outcome
        .items
        .into_iter()
        .map(|item| BatchCancelJobItemResponse {
            job_id: item.job_id,
            ok: item.error.is_none(),
            error: item.error,
        })
        .collect();
    Ok(Json(Data::with_request_id(
        BatchCancelJobsResponse {
            items,
            ok_count: outcome.ok_count,
            failed_count: outcome.failed_count,
        },
        req.0,
    )))
}

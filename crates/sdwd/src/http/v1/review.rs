use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_contract::dto::{
    AssetResponse, BatchReviewItemResponse, BatchReviewRequest, BatchReviewResponse,
    ReviewNoteResponse, ReviewRequest, ReviewSummaryResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::{AssetId, ProjectId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, IdPath, ReqId};
use crate::state::AppState;

use super::assets::asset_response;

pub async fn review(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
    ApiJson(body): ApiJson<ReviewRequest>,
) -> Result<Json<Data<AssetResponse>>, HttpError> {
    let (asset, _note) = state
        .reviews
        .review_with_parameters_async(id, body.action, body.note, body.parameters)
        .await
        .map_err(|e| from_app(e, &req.0))?;
    let response = asset_response(&state, &asset).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(response, req.0)))
}

pub async fn notes(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<List<ReviewNoteResponse>>, HttpError> {
    let notes = state.reviews.notes(id).map_err(|e| from_app(e, &req.0))?;
    let items = notes.iter().map(ReviewNoteResponse::from).collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn batch(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<BatchReviewRequest>,
) -> Result<Json<Data<BatchReviewResponse>>, HttpError> {
    let outcome = state
        .reviews
        .review_many_with_parameters_async(
            &body.asset_ids,
            body.action,
            &body.note,
            body.parameters,
            body.project_id,
        )
        .await
        .map_err(|e| from_app(e, &req.0))?;
    let items = outcome
        .items
        .into_iter()
        .map(|item| BatchReviewItemResponse {
            asset_id: item.asset_id,
            ok: item.error.is_none(),
            error: item.error,
        })
        .collect();
    Ok(Json(Data::with_request_id(
        BatchReviewResponse {
            items,
            ok_count: outcome.ok_count,
            failed_count: outcome.failed_count,
        },
        req.0,
    )))
}

pub async fn summary(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
) -> Result<Json<Data<ReviewSummaryResponse>>, HttpError> {
    let summary = state
        .reviews
        .summary(project_id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        ReviewSummaryResponse {
            pending: summary.pending,
            approved: summary.approved,
            rejected: summary.rejected,
            rework: summary.rework,
            total: summary.total,
        },
        req.0,
    )))
}

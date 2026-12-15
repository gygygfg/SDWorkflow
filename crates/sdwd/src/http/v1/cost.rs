use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    BillReconcileResponse, BillReconcileRowResponse, BillsQuery, BudgetStatusResponse,
    CostAskResponse, CostBillResponse, CostDecisionRequest, CostDecisionResponse,
    CreateBillRequest, UsageQuery, UsageRowResponse, UsageSummaryResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_contract::pagination::PageQuery;
use sdw_domain::ids::CostBillId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn pending(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<List<CostAskResponse>> {
    let items = state
        .costs
        .pending()
        .await
        .into_iter()
        .map(|ask| {
            CostAskResponse::new(
                ask.id,
                ask.summary,
                &ask.estimate,
                ask.local_available,
                ask.local_reason,
                ask.created_at,
            )
        })
        .collect();
    Json(List::new(items, None).with_request_id(req.0))
}

pub async fn budget(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<Data<BudgetStatusResponse>>, HttpError> {
    let status = state
        .costs
        .budget_status("CNY")
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        BudgetStatusResponse {
            currency: status.currency,
            monthly_cap: status.monthly_cap,
            spent: status.spent,
            remaining: status.remaining,
        },
        req.0,
    )))
}

pub async fn usage(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<UsageQuery>,
    req: ReqId,
) -> Result<Json<Data<UsageSummaryResponse>>, HttpError> {
    let days = query.days();
    let since = sdw_domain::time::now_ms() - days as i64 * 86_400_000;
    let rows = state
        .costs
        .usage_summary(since)
        .map_err(|e| from_app(e, &req.0))?;

    let mut summary = UsageSummaryResponse {
        since,
        days,
        currency: "CNY".into(),
        calls: 0,
        estimated_total: 0.0,
        actual_total: 0.0,
        unsettled_calls: 0,
        prompt_tokens: 0,
        completion_tokens: 0,
        media_seconds: 0.0,
        characters: 0,
        rows: Vec::with_capacity(rows.len()),
    };
    for row in rows {
        summary.calls += row.calls;
        summary.estimated_total += row.estimated_total;
        summary.actual_total += row.actual_total;
        summary.unsettled_calls += row.unsettled_calls;
        summary.prompt_tokens += row.prompt_tokens;
        summary.completion_tokens += row.completion_tokens;
        summary.media_seconds += row.media_seconds;
        summary.characters += row.characters;
        summary.rows.push(UsageRowResponse {
            provider: row.provider,
            model: row.model,
            kind: row.kind,
            calls: row.calls,
            estimated_total: row.estimated_total,
            actual_total: row.actual_total,
            unsettled_calls: row.unsettled_calls,
            prompt_tokens: row.prompt_tokens,
            completion_tokens: row.completion_tokens,
            media_seconds: row.media_seconds,
            characters: row.characters,
        });
    }
    summary.estimated_total = sdw_domain::cost::round4(summary.estimated_total);
    summary.actual_total = sdw_domain::cost::round4(summary.actual_total);
    summary.media_seconds = sdw_domain::cost::round4(summary.media_seconds);
    Ok(Json(Data::with_request_id(summary, req.0)))
}

pub async fn list_bills(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<PageQuery>,
    req: ReqId,
) -> Result<Json<List<CostBillResponse>>, HttpError> {
    let page = state
        .billing
        .list(query.limit() as usize, query.cursor())
        .map_err(|e| from_app(e, &req.0))?;
    let items = page.items.into_iter().map(CostBillResponse::from).collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn create_bill(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateBillRequest>,
) -> Result<(StatusCode, Json<Data<CostBillResponse>>), HttpError> {
    let bill = state
        .billing
        .create(sdw_app::billing::NewBill {
            provider: body.provider,
            model: body.model,
            currency: body.currency,
            period_start: body.period_start,
            period_end: body.period_end,
            total: body.total,
            note: body.note,
        })
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(CostBillResponse::from(bill), req.0)),
    ))
}

pub async fn delete_bill(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<CostBillId>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state.billing.delete(id).map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn reconcile_bills(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<BillsQuery>,
    req: ReqId,
) -> Result<Json<Data<BillReconcileResponse>>, HttpError> {
    let result = state
        .billing
        .reconcile(&query.currency(), query.days(), sdw_domain::time::now_ms())
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        BillReconcileResponse {
            currency: result.currency,
            since: result.since,
            until: result.until,
            bills_total: result.bills_total,
            usage_actual: result.usage_actual,
            usage_estimated: result.usage_estimated,
            diff: result.diff,
            bills: result
                .bills
                .into_iter()
                .map(|row| BillReconcileRowResponse {
                    bill: CostBillResponse::from(row.bill),
                    usage_actual: row.usage_actual,
                    usage_estimated: row.usage_estimated,
                    calls: row.calls,
                    diff: row.diff,
                })
                .collect(),
        },
        req.0,
    )))
}

pub async fn decide(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
    ApiJson(body): ApiJson<CostDecisionRequest>,
) -> Json<Data<CostDecisionResponse>> {
    let accepted = state.costs.answer(&id, body.decision).await;
    Json(Data::with_request_id(
        CostDecisionResponse { accepted },
        req.0,
    ))
}

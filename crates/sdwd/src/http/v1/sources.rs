//! 素材来源目录：只读配置 + 已落盘的 bench 分数。

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;

use sdw_app::sources::{SourceScore, SourceSite};
use sdw_contract::dto::{
    AssetLabelResponse, SourceImportRequest as ImportRequest, SourceImportResponse,
    SourceScoreResponse, SourceSearchHitResponse, SourceSearchRequest, SourceSearchResponse,
    SourceSearchSiteResponse, SourceSiteResponse, SourcesResponse,
};
use sdw_contract::envelope::Data;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ReqId};
use crate::state::AppState;

use super::assets::asset_response;

fn site_response(site: SourceSite) -> SourceSiteResponse {
    SourceSiteResponse {
        id: site.id,
        name: site.name,
        kinds: site.kinds,
        access: site.access,
        homepage: site.homepage,
        api_docs: site.api_docs,
        apply_url: site.apply_url,
        auth_env: site.auth_env,
        license: site.license,
        license_url: site.license_url,
        commercial_ok: site.commercial_ok,
        license_risk: site.license_risk,
        notes: site.notes,
        unverified: site.unverified,
        rank: site.rank,
        score: site.score.map(score_response),
    }
}

fn score_response(score: SourceScore) -> SourceScoreResponse {
    SourceScoreResponse {
        total: score.total,
        grade: score.grade,
        samples: score.samples,
        p95_ms: score.p95_ms,
        items: score.items,
        why: score.why,
        ruler: score.ruler,
        checked_at: score.checked_at,
    }
}

pub async fn list(State(state): State<Arc<AppState>>, req: ReqId) -> Json<Data<SourcesResponse>> {
    let sites: Vec<SourceSiteResponse> = state
        .sources
        .list()
        .into_iter()
        .map(site_response)
        .collect();
    let ranked_count = sites.iter().filter(|site| site.rank.is_some()).count();
    let unverified_count = sites.iter().filter(|site| site.unverified).count();
    Json(Data::with_request_id(
        SourcesResponse {
            sites,
            ranked_count,
            unverified_count,
        },
        req.0,
    ))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<SourceSiteResponse>>, HttpError> {
    let site = state.sources.get(&id).ok_or_else(|| {
        HttpError::not_found(format!("素材源 {id} 不存在")).with_request_id(&req.0)
    })?;
    Ok(Json(Data::with_request_id(site_response(site), req.0)))
}

pub async fn search(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<SourceSearchRequest>,
) -> Result<Json<Data<SourceSearchResponse>>, HttpError> {
    let q = body.q.trim().to_string();
    if q.is_empty() {
        return Err(HttpError::validation("搜索词不能为空").with_request_id(&req.0));
    }
    if let Some(site) = body.site.as_deref() {
        if !state.source_search.has_site(site) {
            return Err(
                HttpError::not_found(format!("素材源 {site} 不存在")).with_request_id(&req.0)
            );
        }
    }
    let report = state
        .source_search
        .search(sdw_app::ports::SourceSearchQuery {
            q,
            kind: body.kind,
            site: body.site,
            limit: body.limit.clamp(1, sdw_app::source_search::MAX_LIMIT),
        })
        .await;
    Ok(Json(Data::with_request_id(
        SourceSearchResponse {
            results: report
                .results
                .into_iter()
                .map(|hit| SourceSearchHitResponse {
                    site: hit.site,
                    id: hit.id,
                    title: hit.title,
                    kind: hit.kind,
                    page_url: hit.page_url,
                    download_url: hit.download_url,
                    preview_url: hit.preview_url,
                    license: hit.license,
                    author: hit.author,
                    width: hit.width,
                    height: hit.height,
                    commercial_ok: hit.commercial_ok,
                })
                .collect(),
            sites: report
                .sites
                .into_iter()
                .map(|site| SourceSearchSiteResponse {
                    site: site.site,
                    status: site.status,
                    reason: site.reason,
                    count: site.count,
                    elapsed_ms: site.elapsed_ms,
                })
                .collect(),
        },
        req.0,
    )))
}

pub async fn import(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<ImportRequest>,
) -> Result<(StatusCode, Json<Data<SourceImportResponse>>), HttpError> {
    let hit = body.hit;
    let outcome = state
        .source_import
        .import(sdw_app::source_import::SourceImportRequest {
            project_id: body.project_id,
            hit: sdw_app::ports::SourceHit {
                site: hit.site,
                id: hit.id,
                title: hit.title,
                kind: hit.kind,
                page_url: hit.page_url,
                download_url: hit.download_url,
                preview_url: hit.preview_url,
                license: hit.license,
                author: hit.author,
                width: hit.width,
                height: hit.height,
                commercial_ok: hit.commercial_ok,
            },
        })
        .await
        .map_err(|e| from_app(e, &req.0))?;
    let asset = asset_response(&state, &outcome.asset).map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            SourceImportResponse {
                asset,
                labels: outcome
                    .labels
                    .iter()
                    .map(AssetLabelResponse::from)
                    .collect(),
            },
            req.0,
        )),
    ))
}

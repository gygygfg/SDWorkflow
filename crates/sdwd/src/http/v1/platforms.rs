//! 平台接口：配置、登录会话、发布、作品同步。
//!
//! 这里只做协议适配；浏览器自动化在 `sdw-adapters`，规则在 `sdw-app::platform`。

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;

use sdw_app::platform::{PlatformView, PublishInput};
use sdw_contract::dto::{
    LoginStartResponse, LoginStatusResponse, PlatformAccountResponse, PlatformLoginRequest,
    PlatformResponse, PlatformSyncResponse, PlatformWorkResponse, PlatformWorksResponse,
    PlatformsResponse, PublishRecordResponse, PublishRequest, PublishStartResponse,
};
use sdw_contract::envelope::{Data, List};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ReqId};
use crate::state::AppState;

const DATA_SOURCE: &str = "config/platforms.yaml（从 v1 legacy/config/platforms.yaml 迁移）";

fn platform_response(view: PlatformView) -> PlatformResponse {
    PlatformResponse {
        id: view.spec.id.clone(),
        label: view.spec.label.clone(),
        login_methods: view.spec.login_methods.clone(),
        login_url: view.spec.login_url.clone(),
        data_url: view.spec.data_url.clone(),
        publish_url: view.spec.publish_url.clone(),
        publish_enabled: view.spec.publish.enabled,
        unverified: view.spec.unverified,
        data_source: DATA_SOURCE.to_string(),
        connected: view.connected(),
        account: view.account.map(|account| PlatformAccountResponse {
            platform: account.platform,
            display_name: account.display_name,
            profile_dir: account.profile_dir,
            cookie_count: account.cookie_count,
            last_login_at: account.last_login_at,
            status: account.status,
        }),
    }
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<Data<PlatformsResponse>>, HttpError> {
    let views = state.platforms.list().map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        PlatformsResponse {
            platforms: views.into_iter().map(platform_response).collect(),
            verified: state.platforms.catalog().verified,
            config_source: "config/platforms.yaml".into(),
        },
        req.0,
    )))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<PlatformResponse>>, HttpError> {
    let view = state.platforms.get(&id).map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(platform_response(view), req.0)))
}

pub async fn login(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
    ApiJson(body): ApiJson<PlatformLoginRequest>,
) -> Result<(StatusCode, Json<Data<LoginStartResponse>>), HttpError> {
    let open = state
        .platforms
        .start_login(&id, body.project_id)
        .await
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(Data::with_request_id(
            LoginStartResponse {
                session_id: open.session_id,
                status: open.status,
                login_url: open.url,
                headed: open.headed,
                reused: open.reused,
                message: open.message,
            },
            req.0,
        )),
    ))
}

pub async fn login_status(
    State(state): State<Arc<AppState>>,
    Path((id, session_id)): Path<(String, String)>,
    req: ReqId,
) -> Result<Json<Data<LoginStatusResponse>>, HttpError> {
    let view = state
        .platforms
        .login_status(&id, &session_id)
        .await
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        LoginStatusResponse {
            session_id: view.session_id,
            platform: view.platform,
            status: view.status,
            started_at: view.started_at,
            expires_at: view.expires_at,
            account_id: view.account_id.map(|id| id.to_string()),
            message: view.message,
            url: view.url,
            cookie_count: view.cookie_count,
            matched_cookies: view.matched_cookies,
        },
        req.0,
    )))
}

pub async fn logout(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state
        .platforms
        .logout(&id)
        .await
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn publish(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
    ApiJson(body): ApiJson<PublishRequest>,
) -> Result<(StatusCode, Json<Data<PublishStartResponse>>), HttpError> {
    let start = state
        .platforms
        .publish(
            &id,
            PublishInput {
                asset_id: body.asset_id,
                title: body.title,
                desc: body.desc,
                tags: body.tags,
                cover_asset_id: body.cover_asset_id,
            },
        )
        .map_err(|e| from_app(e, &req.0))?;
    let job_id = start.job_id;
    let record = start.record;
    let record_id = record.id;
    let task = state.platforms.clone();
    let platform = id.clone();
    tokio::spawn(async move {
        task.run_publish(&platform, record_id, job_id).await;
    });
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            PublishStartResponse {
                job_id: job_id.to_string(),
                record: record.into(),
            },
            req.0,
        )),
    ))
}

pub async fn publishes(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<List<PublishRecordResponse>>, HttpError> {
    let records = state
        .platforms
        .publishes(&id, 100)
        .map_err(|e| from_app(e, &req.0))?;
    let items: Vec<PublishRecordResponse> = records.into_iter().map(Into::into).collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn sync(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<PlatformSyncResponse>>, HttpError> {
    let outcome = state
        .platforms
        .sync(&id)
        .await
        .map_err(|e| from_app(e, &req.0))?;
    let unverified = state
        .platforms
        .get(&id)
        .map(|view| view.spec.unverified)
        .unwrap_or(true);
    Ok(Json(Data::with_request_id(
        PlatformSyncResponse {
            works: outcome
                .works
                .into_iter()
                .map(PlatformWorkResponse::from)
                .collect(),
            last_synced_at: outcome.last_synced_at,
            source: outcome.source,
            note: outcome.note,
            response_count: outcome.response_count,
            unverified,
        },
        req.0,
    )))
}

pub async fn works(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<PlatformWorksResponse>>, HttpError> {
    let view = state
        .platforms
        .works(&id)
        .map_err(|e| from_app(e, &req.0))?;
    let unverified = state
        .platforms
        .get(&id)
        .map(|platform| platform.spec.unverified)
        .unwrap_or(true);
    Ok(Json(Data::with_request_id(
        PlatformWorksResponse {
            works: view
                .works
                .into_iter()
                .map(PlatformWorkResponse::from)
                .collect(),
            last_synced_at: view.last_synced_at,
            unverified,
        },
        req.0,
    )))
}

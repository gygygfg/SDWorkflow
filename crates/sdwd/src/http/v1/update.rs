use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;

use sdw_contract::dto::{UpdateApplyResponse, UpdateStatusResponse};
use sdw_contract::envelope::Data;
use sdw_contract::error::{ApiError, ErrorCode};

use crate::http::error::HttpError;
use crate::http::extractors::ReqId;
use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct UpdateApplyQuery {
    #[serde(default)]
    target: Option<String>,
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<UpdateStatusResponse>> {
    Json(Data::with_request_id(state.update.status(), req.0))
}

pub async fn check(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<UpdateStatusResponse>> {
    Json(Data::with_request_id(state.update.check().await, req.0))
}

pub async fn apply(
    State(state): State<Arc<AppState>>,
    Query(query): Query<UpdateApplyQuery>,
    req: ReqId,
) -> Result<Json<Data<UpdateApplyResponse>>, HttpError> {
    let result = match query.target.as_deref().unwrap_or("desktop") {
        "desktop" => state.update.apply(false).await,
        "mobile" => state.update.apply_mobile().await,
        other => Err(format!("不支持的更新目标：{other}")),
    };
    result
        .map(|result| Json(Data::with_request_id(result, req.0)))
        .map_err(|message| HttpError::validation(format!("更新失败：{message}")))
}

/// 已认证设备专用：经桌面端验签/校验后转发移动端 APK。
///
/// 浏览器不能直接命中这里（没有设备 token）；它只用于 Rune 客户端在
/// `POST /update/apply?target=mobile` 成功后执行原生下载安装。
pub async fn mobile_apk(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let (version, bytes) = state.update.mobile_apk().await.map_err(|message| {
        HttpError::new(ApiError::new(
            ErrorCode::UpstreamError,
            format!("移动端安装包校验失败：{message}"),
        ))
        .with_request_id(req.0.clone())
    })?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.android.package-archive"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(value) = HeaderValue::from_str(&bytes.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    if let Ok(value) = HeaderValue::from_str(&version) {
        headers.insert("x-sdw-update-version", value);
    }
    Ok((StatusCode::OK, headers, bytes).into_response())
}

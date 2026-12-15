use std::fmt::Display;
use std::str::FromStr;

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use axum::Json;
use serde::de::DeserializeOwned;

use crate::http::error::HttpError;
use crate::http::middleware::RequestId;

/// 请求 ID 提取器。中间件必须已经插入 extension。
pub struct ReqId(pub String);

#[async_trait::async_trait]
impl<S> FromRequestParts<S> for ReqId
where
    S: Send + Sync,
{
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<RequestId>()
            .cloned()
            .map(|r| ReqId(r.0))
            .ok_or_else(|| HttpError::internal("缺少 request id"))
    }
}

/// JSON 请求体，解析失败统一成 422 + 统一错误形状。
pub struct ApiJson<T>(pub T);

#[async_trait::async_trait]
impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = HttpError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(value)| ApiJson(value))
            .map_err(|e| HttpError::validation(format!("请求体不合法: {e}")))
    }
}

/// 查询参数，解析失败统一成 422。
pub struct ApiQuery<T>(pub T);
#[async_trait::async_trait]
impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(value)| ApiQuery(value))
            .map_err(|e| HttpError::validation(format!("查询参数不合法: {e}")))
    }
}

/// 原始字节请求体（素材上传）。超过 body limit 返回 413。
pub struct ApiBytes(pub Bytes);

#[async_trait::async_trait]
impl<S> FromRequest<S> for ApiBytes
where
    S: Send + Sync,
{
    type Rejection = HttpError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        Bytes::from_request(req, state)
            .await
            .map(ApiBytes)
            .map_err(|e| {
                // 不能靠 Display 字符串判断：axum 只给 "Failed to buffer the request body"。
                if matches!(
                    &e,
                    axum::extract::rejection::BytesRejection::FailedToBufferBody(
                        axum::extract::rejection::FailedToBufferBody::LengthLimitError(_)
                    )
                ) {
                    HttpError::payload_too_large("请求体超过大小限制（素材上限 64 MB）")
                } else {
                    HttpError::validation(format!("请求体不合法: {e}"))
                }
            })
    }
}

/// 路径里的强类型 ID，非法 UUID 返回 422 而不是 axum 默认的纯文本。
pub struct IdPath<T>(pub T);

#[async_trait::async_trait]
impl<S, T> FromRequestParts<S> for IdPath<T>
where
    S: Send + Sync,
    T: FromStr + Send + Sync + 'static,
    T::Err: Display,
{
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(raw) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| HttpError::validation("路径参数不合法"))?;
        raw.parse::<T>()
            .map(IdPath)
            .map_err(|e| HttpError::validation(format!("非法 ID: {e}")))
    }
}

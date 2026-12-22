use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use sdw_app::AppError;
use sdw_contract::error::{ApiError, ErrorCode};
use sdw_domain::DomainError;

/// `sdw-contract` 不依赖 axum，所以本地包一层实现 `IntoResponse`。
pub struct HttpError(pub ApiError);

impl HttpError {
    pub fn new(error: ApiError) -> Self {
        Self(error)
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self(ApiError::validation(message))
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self(ApiError::not_found(message))
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self(ApiError::unauthorized(message))
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self(ApiError::payload_too_large(message))
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self(ApiError::internal(message))
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.0.body.request_id = Some(request_id.into());
        self
    }

    pub fn status(&self) -> StatusCode {
        StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let status = self.status();
        (status, Json(self.0.response())).into_response()
    }
}

/// 应用错误 → 传输错误。内部错误不把 SQL / 路径细节暴露给客户端。
pub fn from_app(error: AppError, request_id: &str) -> HttpError {
    let api = match error {
        AppError::Domain(err) => match err {
            DomainError::Validation(message) => ApiError::validation(message),
            DomainError::NotFound(message) => ApiError::not_found(message),
            DomainError::Conflict(message) => ApiError::conflict(message),
            DomainError::InvalidTransition { from, to } => {
                ApiError::conflict(format!("状态不能从 {from} 变成 {to}"))
            }
        },
        AppError::NotFound(message) => ApiError::not_found(message),
        AppError::Conflict(message) => ApiError::conflict(message),
        AppError::RevisionConflict { current } => ApiError::new(
            ErrorCode::RevisionConflict,
            "数据已被其他端修改，请刷新后重试",
        )
        .with_details(serde_json::json!({ "current_revision": current })),
        AppError::Unavailable(message) => ApiError::new(ErrorCode::Unavailable, message),
        AppError::Upstream(message) => ApiError::new(ErrorCode::UpstreamError, message),
        AppError::Internal(message) => {
            // 服务端排障看结构化日志；对外只返回通用 500，不泄露内部细节。
            crate::logging::log(
                crate::logging::Level::Error,
                "internal_error",
                serde_json::json!({ "message": message }),
            );
            eprintln!("internal error: {message}");
            ApiError::internal("服务内部错误")
        }
    };
    HttpError(api.with_request_id(request_id.to_string()))
}

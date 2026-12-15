//! 统一错误契约。
//!
//! HTTP 状态码在契约层给出，`sdw-app` 的 `AppError` 由 transport 映射到这里。
//! 这样领域层/服务层不需要知道 HTTP。

use std::fmt;

use serde::{Deserialize, Serialize};

use ErrorCode::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    ValidationError,
    PayloadTooLarge,
    NotFound,
    Conflict,
    RevisionConflict,
    Unauthorized,
    Forbidden,
    RateLimited,
    UpstreamError,
    Unavailable,
    Cancelled,
    Internal,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ValidationError => "validation_error",
            PayloadTooLarge => "payload_too_large",
            NotFound => "not_found",
            Conflict => "conflict",
            RevisionConflict => "revision_conflict",
            Unauthorized => "unauthorized",
            Forbidden => "forbidden",
            RateLimited => "rate_limited",
            UpstreamError => "upstream_error",
            Unavailable => "unavailable",
            Cancelled => "cancelled",
            Internal => "internal",
        }
    }

    pub fn http_status(self) -> u16 {
        match self {
            ValidationError => 422,
            PayloadTooLarge => 413,
            NotFound => 404,
            Conflict | RevisionConflict => 409,
            Unauthorized => 401,
            Forbidden => 403,
            RateLimited => 429,
            UpstreamError => 502,
            Unavailable => 503,
            Cancelled => 499,
            Internal => 500,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: ErrorBody,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub body: ErrorBody,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            status: code.http_status(),
            body: ErrorBody {
                code,
                message: message.into(),
                details: None,
                request_id: None,
            },
        }
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(ValidationError, message)
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self::new(PayloadTooLarge, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(NotFound, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(Conflict, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(Internal, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(Unauthorized, message)
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.body.request_id = Some(request_id.into());
        self
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.body.details = Some(details);
        self
    }

    pub fn response(&self) -> ErrorResponse {
        ErrorResponse {
            error: self.body.clone(),
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.body.code, self.body.message)
    }
}

impl std::error::Error for ApiError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_have_stable_wire_names_and_status() {
        let cases = [
            (ValidationError, "validation_error", 422),
            (PayloadTooLarge, "payload_too_large", 413),
            (NotFound, "not_found", 404),
            (Conflict, "conflict", 409),
            (RevisionConflict, "revision_conflict", 409),
            (Unauthorized, "unauthorized", 401),
            (Forbidden, "forbidden", 403),
            (RateLimited, "rate_limited", 429),
            (UpstreamError, "upstream_error", 502),
            (Unavailable, "unavailable", 503),
            (Cancelled, "cancelled", 499),
            (Internal, "internal", 500),
        ];
        for (code, name, status) in cases {
            assert_eq!(code.as_str(), name);
            assert_eq!(code.http_status(), status);
        }
    }

    #[test]
    fn error_serializes_as_nested_error_object() {
        let err = ApiError::validation("名字不能为空")
            .with_request_id("req_1")
            .with_details(serde_json::json!({"field": "name"}));
        let json = serde_json::to_value(err.response()).unwrap();
        assert_eq!(json["error"]["code"], "validation_error");
        assert_eq!(json["error"]["message"], "名字不能为空");
        assert_eq!(json["error"]["details"]["field"], "name");
        assert_eq!(json["error"]["request_id"], "req_1");
    }

    #[test]
    fn error_omits_absent_optional_fields() {
        let json = serde_json::to_value(ApiError::not_found("x").response()).unwrap();
        assert!(json["error"].get("details").is_none());
        assert!(json["error"].get("request_id").is_none());
    }
}

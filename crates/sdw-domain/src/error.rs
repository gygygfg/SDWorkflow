//! 领域错误。错误码与 HTTP 的映射在 `sdw-contract` / `sdwd` 完成，
//! 领域层不依赖任何传输协议。

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    #[error("{0}")]
    Validation(String),

    #[error("{0} 不存在")]
    NotFound(String),

    #[error("{0}")]
    Conflict(String),

    #[error("状态不能从 {from} 变成 {to}")]
    InvalidTransition {
        from: &'static str,
        to: &'static str,
    },
}

impl DomainError {
    pub fn validation(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict(message.into())
    }
}

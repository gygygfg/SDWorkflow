//! SDWorkflow v2 对外契约。
//!
//! 这一层是前后端唯一的共享面：DTO、错误码、分页、事件、路由清单。
//! 它不依赖 axum / rusqlite / 业务实现。

pub mod dto;
pub mod envelope;
pub mod error;
pub mod events;
pub mod openapi;
pub mod pagination;
pub mod routes;

/// 业务 API 统一前缀。bootstrap protocol（`/lan/*` 等）不在这里。
pub const API_PREFIX: &str = "/api/v1";

//! 应用服务层：用例编排与端口定义。
//!
//! 这一层不依赖 axum、rusqlite、reqwest。仓储、事件总线、外部模型
//! 都通过 trait 注入，方便单测和替换。

pub mod adobe;
pub mod agent;
pub mod analysis;
pub mod asr;
pub mod asset;
pub mod billing;
pub mod blockout;
pub mod branch;
pub mod builtin_assets;
pub mod character;
pub mod config;
pub mod cost;
pub mod device;
pub mod episode;
pub mod error;
pub mod export;
pub mod jianying;
pub mod job;
pub mod library;
pub mod model_executor;
pub mod models;
pub mod pack;
pub mod page;
pub mod platform;
pub mod playbooks;
pub mod ports;
pub mod project;
pub mod prompt;
pub mod review;
pub mod review_check;
pub mod source_import;
pub mod source_search;
pub mod sources;
pub mod style_assets;
pub mod styles;
pub mod timeline;
pub mod worker;
pub mod workflow;
pub mod workspace;

pub use error::AppError;
pub use page::Page;

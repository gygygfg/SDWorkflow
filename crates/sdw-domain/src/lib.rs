//! SDWorkflow v2 领域层。
//!
//! 这一层只放实体、值对象、状态机和纯规则。它不知道 HTTP、SQLite、
//! ComfyUI、云模型或文件系统。所有依赖都必须指向内部。

pub mod agent;
pub mod asset;
pub mod bill;
pub mod blockout;
pub mod branch;
pub mod character;
pub mod config;
pub mod cost;
pub mod device;
pub mod episode;
pub mod error;
pub mod events;
pub mod ids;
pub mod job;
pub mod library;
pub mod media;
pub mod models;
pub mod platform;
pub mod project;
pub mod prompt;
pub mod resource;
pub mod review;
pub mod stage;
pub mod time;
pub mod timeline;
pub mod workflow;

pub use error::DomainError;

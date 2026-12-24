//! SDWorkflow v2 SQLite 仓储实现。
//!
//! 这里实现 `sdw-app` 定义的仓储 trait；HTTP 层不直接接触 SQL。

mod agent_db;
pub mod db;
pub mod repo;
#[cfg(feature = "perf-seed")]
pub mod seed;

pub use db::{Db, StoreError, SCHEMA_VERSION};
pub use repo::config::{backfill_model_config, seed_model_config_defaults};

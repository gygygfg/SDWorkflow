//! sdwd v2：HTTP transport + 组合根。
//!
//! 这里只做组装和协议适配；业务规则在 `sdw-domain`，用例在 `sdw-app`，
//! SQL 在 `sdw-store`，外部能力在 `sdw-adapters`。

pub mod bootstrap;
pub mod device_env;
pub mod diagnostics;
pub mod http;
pub mod jianying_focus;
pub mod log_upload;
pub mod logging;
pub mod p2p;
pub mod platform;
pub mod relay;
pub mod sources_bench;
pub mod state;
pub mod tls;
pub mod update;
pub mod update_verify;
#[cfg(any(windows, test))]
pub mod winrt;

pub use state::AppState;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DiagnosticsCounts {
    pub projects: i64,
    pub assets: i64,
    pub jobs_queued: i64,
    pub jobs_running: i64,
    pub jobs_succeeded: i64,
    pub jobs_failed: i64,
    pub jobs_cancelled: i64,
    pub active_labels: i64,
    pub events: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DiagnosticsCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DiagnosticsResponse {
    pub version: String,
    pub schema_version: i64,
    pub uptime_ms: u64,
    pub started_at_ms: i64,
    pub platform: String,
    pub home: String,
    pub db_path: String,
    pub db_size_bytes: u64,
    pub log_path: String,
    pub log_size_bytes: u64,
    pub token_configured: bool,
    pub tls_enabled: bool,
    pub update_configured: bool,
    pub log_upload_configured: bool,
    pub counts: DiagnosticsCounts,
    pub checks: Vec<DiagnosticsCheck>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LogUploadRequest {
    /// 上传备注（例如「更新检查失败：…」），只用于本机日志索引。
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LogUploadResponse {
    pub ok: bool,
    /// 本机日志里的上传 ID（文件名前缀）。
    pub id: String,
    /// 本次上传的日志字节数。
    pub bytes: u64,
}

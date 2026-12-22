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
pub struct DiagnosticsLogCounts {
    pub error: usize,
    pub warn: usize,
    pub info: usize,
    pub debug: usize,
    pub other: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DiagnosticsLogEntry {
    #[serde(default)]
    pub ts: Option<i64>,
    pub level: String,
    pub event: String,
    #[schema(value_type = Object)]
    pub fields: serde_json::Value,
    /// 已脱敏的完整 JSON 行，便于直接复制。
    pub line: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DiagnosticsLogsQuery {
    /// all / debug / info / warn / error
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DiagnosticsLogsResponse {
    pub path: String,
    pub level: String,
    pub total: usize,
    pub returned: usize,
    pub truncated: bool,
    pub counts: DiagnosticsLogCounts,
    pub entries: Vec<DiagnosticsLogEntry>,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LogUploadSettingsResponse {
    /// 是否已有可用的地址与 Token。
    pub configured: bool,
    /// 日志收集服务地址；不包含 Token。
    pub url: String,
    /// 是否已设置 Token；永不返回 Token 明文。
    pub token_set: bool,
    /// Token 的打码前缀，便于确认当前配置的是哪一份。
    pub token_hint: String,
    /// 配置来源：none / env / package / file。
    pub source: String,
    /// 是否允许在「配置 → 诊断」里修改。
    pub editable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateLogUploadSettingsRequest {
    /// 日志收集服务地址，仅支持 http/https。
    #[serde(default)]
    pub url: String,
    /// 上传 Token；留空表示保留已保存的 Token。
    #[serde(default)]
    pub token: String,
}

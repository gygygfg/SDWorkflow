use serde::{Deserialize, Serialize};

use sdw_domain::ids::{BranchId, ProjectId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ExportResponse {
    pub id: String,
    pub project_id: ProjectId,
    /// 导出时使用的分支；旧记录可能为空。
    #[serde(default)]
    pub branch_id: Option<BranchId>,
    /// 导出格式：`mp4` / `zip`。
    pub format: String,
    /// 下载时使用的文件名。
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: i64,
    /// 本机导出文件的绝对路径；远程/内存合成器为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ExportIssueResponse {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub asset_id: Option<sdw_domain::ids::AssetId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ExportUnreviewedResponse {
    pub asset_id: sdw_domain::ids::AssetId,
    pub review_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ExportTimelineSummaryResponse {
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    /// 主轨按顺序拼接后的时长。
    pub duration_ms: u64,
    pub video_clips: usize,
    pub overlay_clips: usize,
    pub audio_clips: usize,
    pub subtitles: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ExportCheckResponse {
    pub project_id: ProjectId,
    /// 没有 blocker 时为 true。
    pub ok: bool,
    pub blockers: Vec<ExportIssueResponse>,
    pub warnings: Vec<ExportIssueResponse>,
    pub unreviewed: Vec<ExportUnreviewedResponse>,
    pub timeline: Option<ExportTimelineSummaryResponse>,
    pub ffmpeg: bool,
    pub subtitle_font: bool,
    /// 导出根目录的绝对路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_dir: Option<String>,
    /// 导出目录当前占用字节数。
    #[serde(default)]
    pub export_total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchExportRequest {
    /// 1–20 个不重复工程，按数组顺序导出。
    pub project_ids: Vec<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchExportItemResponse {
    pub project_id: ProjectId,
    pub ok: bool,
    #[serde(default)]
    pub export: Option<ExportResponse>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchExportResponse {
    pub items: Vec<BatchExportItemResponse>,
    pub ok_count: usize,
    pub failed_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct JianYingExportResponse {
    pub export: ExportResponse,
    pub draft_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_dir: Option<String>,
    pub duration_ms: u64,
    pub clip_count: usize,
    pub warnings: Vec<String>,
}

//! Adobe 工程（Photoshop / Premiere / Animate）相关 DTO。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeOpenQuery {
    pub filename: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AdobeLayerResponse {
    pub index: usize,
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    pub blend: String,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AdobeBitmapResponse {
    pub index: usize,
    pub asset_id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AdobeClipResponse {
    pub layer: usize,
    pub start_frame: u32,
    pub duration_frames: u32,
    pub name: String,
    pub bitmap: Option<usize>,
    pub asset_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AdobeSequenceResponse {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub track_count: usize,
    pub clip_count: usize,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AdobeOpenResponse {
    pub asset_id: String,
    pub project_id: String,
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub layer_count: usize,
    pub layers: Vec<AdobeLayerResponse>,
    pub bitmaps: Vec<AdobeBitmapResponse>,
    pub clips: Vec<AdobeClipResponse>,
    pub sequences: Vec<AdobeSequenceResponse>,
    pub media_paths: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeSavePsdLayer {
    pub name: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_opacity")]
    pub opacity: u8,
    #[serde(default)]
    pub blend: Option<String>,
    #[serde(default)]
    pub left: i32,
    #[serde(default)]
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// 图层 PNG 的 base64（不带 data: 前缀）。
    pub png_base64: String,
}

fn default_true() -> bool {
    true
}

fn default_opacity() -> u8 {
    255
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeSavePsdRequest {
    #[serde(default)]
    pub filename: Option<String>,
    pub width: u32,
    pub height: u32,
    pub layers: Vec<AdobeSavePsdLayer>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeExportRequest {
    #[serde(default)]
    pub branch_id: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AdobeExportResponse {
    pub asset_id: String,
    pub filename: String,
    pub size_bytes: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeImportRequest {
    #[serde(default)]
    pub sequence_index: Option<usize>,
    #[serde(default)]
    pub branch_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AdobeImportResponse {
    pub branch_id: String,
    pub branch_name: String,
    pub revision: u64,
    pub track_count: usize,
    pub clip_count: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeLayerQuery {
    #[serde(default)]
    pub index: usize,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobePreviewQuery {
    #[serde(default)]
    pub w: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeDownloadQuery {
    #[serde(default)]
    pub filename: Option<String>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct AdobeBranchQuery {
    #[serde(default)]
    pub branch_id: Option<String>,
}

//! 风格卡 DTO（内置全局 + 自定义全局/工程）。

use serde::{Deserialize, Serialize};

use sdw_domain::ids::{AssetId, ProjectId};
use sdw_domain::library::ResourceScope;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StylePaletteResponse {
    pub bg: String,
    pub ink: String,
    pub accent: String,
    pub extra: Vec<String>,
    pub grade: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StyleSourceResponse {
    pub repo: String,
    pub license: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StyleFontsResponse {
    pub title: String,
    pub body: String,
    pub mono: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StyleMotionResponse {
    pub bpm: u32,
    pub cut_frames: u32,
    pub easing: String,
    pub camera: String,
    pub transition: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StyleCardResponse {
    pub id: String,
    pub scope: ResourceScope,
    pub project_id: Option<ProjectId>,
    pub name: String,
    pub en: String,
    /// 高频爆款；界面用 ★ 标记并排在同家族前面。
    #[serde(default)]
    pub hot: bool,
    /// 9 个视觉家族之一：film / chinese / anime / sci_fi / painting / craft_3d / retro_print / graphic / experimental
    pub family: String,
    pub tags: Vec<String>,
    pub summary: String,
    pub use_for: Vec<String>,
    pub aspect: Vec<String>,
    pub palette: StylePaletteResponse,
    pub texture: String,
    pub text_policy: String,
    pub image_prompt: String,
    pub video_prompt: String,
    pub negative: String,
    pub checks: Vec<String>,
    pub source: StyleSourceResponse,
    pub fonts: StyleFontsResponse,
    pub motion: StyleMotionResponse,
    pub ref_dir: String,
    #[serde(default)]
    pub thumbnail_asset_id: Option<AssetId>,
    /// 生图模型次序（`provider:model`）；严格按顺序选择并备用。
    #[serde(default)]
    pub image_model_order: Vec<String>,
    /// 生视频模型次序（`provider:model`）；严格按顺序选择并备用。
    #[serde(default)]
    pub video_model_order: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub builtin: bool,
    pub readonly: bool,
    /// 这张卡能找到真实首帧（随包内置、用户生成或已安装参考包）。
    #[serde(default)]
    pub has_frame: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StyleCardInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub en: String,
    #[serde(default)]
    pub hot: bool,
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub use_for: Vec<String>,
    #[serde(default)]
    pub aspect: Vec<String>,
    #[serde(default)]
    pub palette: StylePaletteResponse,
    #[serde(default)]
    pub texture: String,
    #[serde(default)]
    pub text_policy: String,
    #[serde(default)]
    pub image_prompt: String,
    #[serde(default)]
    pub video_prompt: String,
    #[serde(default)]
    pub negative: String,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub fonts: StyleFontsResponse,
    #[serde(default)]
    pub motion: StyleMotionResponse,
    #[serde(default)]
    pub thumbnail_asset_id: Option<AssetId>,
    #[serde(default)]
    pub image_model_order: Vec<String>,
    #[serde(default)]
    pub video_model_order: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateStyleCardRequest {
    #[serde(default)]
    pub scope: ResourceScope,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub card: StyleCardInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StyleAssetPackResponse {
    pub id: String,
    pub label: String,
    pub url: String,
    pub mirror: String,
    pub bytes: u64,
    pub sha256: String,
    pub format: String,
    pub install_dir: String,
    pub includes: Vec<String>,
    pub note: String,
    pub installed: bool,
    pub ready: bool,
    pub image_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StyleAssetsResponse {
    pub enabled: bool,
    pub root: String,
    pub packs: Vec<StyleAssetPackResponse>,
}

//! 风格卡 DTO（只读目录）。

use serde::{Deserialize, Serialize};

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
pub struct StyleCardResponse {
    pub id: String,
    pub name: String,
    pub en: String,
    /// mg = 整片动效；drama = 影视/短剧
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
    /// 参考帧包已安装且这张卡能找到首帧。
    #[serde(default)]
    pub has_frame: bool,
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

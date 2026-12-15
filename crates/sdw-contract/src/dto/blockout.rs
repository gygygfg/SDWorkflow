//! 3D 白模 DTO。场景类型直接复用 domain（已启用 openapi feature）。

pub use sdw_domain::blockout::{
    BlockoutAnimation, BlockoutCamera, BlockoutCameraKey, BlockoutLight, BlockoutObject,
    BlockoutScene, BlockoutShape,
};

use serde::{Deserialize, Serialize};

use sdw_domain::ids::AssetId;

use crate::dto::AssetResponse;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockoutSaveRequest {
    pub scene: BlockoutScene,
    /// 0 表示新建；已有场景时必须等于当前 revision，否则 409。
    pub expected_revision: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockoutResponse {
    pub revision: i64,
    /// 还没保存过时为 null；`template` 始终有值，供前端「载入模板」。
    pub scene: Option<BlockoutScene>,
    pub exists: bool,
    #[serde(default)]
    pub updated_at: Option<i64>,
    pub template: BlockoutScene,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockoutVideoRequest {
    /// 按播放顺序排列的运镜帧（必须是本工程的图片素材）。
    pub frame_asset_ids: Vec<AssetId>,
    /// 帧率：1–60；每帧时长 = 1000/fps。
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    /// rgb / depth / normal，默认 rgb。
    #[serde(default)]
    pub channel: Option<String>,
    /// 白模 revision，仅用于打标签。
    #[serde(default)]
    pub revision: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockoutVideoResponse {
    /// 合成后的 MP4 已作为普通视频素材入库。
    pub asset: AssetResponse,
    pub fps: u32,
    pub frames: usize,
    pub duration_ms: u64,
    /// 相同帧序/帧率时去重命中已有素材。
    pub deduplicated: bool,
}

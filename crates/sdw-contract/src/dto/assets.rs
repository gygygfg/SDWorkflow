use sdw_domain::asset::{Asset, AssetKind, MediaState, Quality, ReviewState};
use sdw_domain::ids::{AssetId, ProjectId, SlotId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UploadAssetQuery {
    pub filename: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ThumbQuery {
    #[serde(default)]
    pub w: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AddAssetLabelRequest {
    pub key: String,
    pub value: String,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RemoveAssetLabelRequest {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AssetLabelResponse {
    pub key: String,
    pub value: String,
    pub source: String,
    pub created_at: i64,
    pub removed_at: Option<i64>,
}

impl From<&sdw_domain::asset::AssetLabel> for AssetLabelResponse {
    fn from(label: &sdw_domain::asset::AssetLabel) -> Self {
        Self {
            key: label.key.clone(),
            value: label.value.clone(),
            source: label.source.clone(),
            created_at: label.created_at,
            removed_at: label.removed_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct VideoShotResponse {
    pub start_s: f64,
    pub end_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct VideoShotsResponse {
    pub asset_id: sdw_domain::ids::AssetId,
    pub duration_s: f64,
    pub shots: Vec<VideoShotResponse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AssetResponse {
    pub id: AssetId,
    pub project_id: ProjectId,
    pub slot_id: Option<SlotId>,
    pub kind: AssetKind,
    pub hash: String,
    pub rel_path: String,
    pub size_bytes: u64,
    pub media_state: MediaState,
    pub review_state: ReviewState,
    pub quality: Quality,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<&Asset> for AssetResponse {
    fn from(a: &Asset) -> Self {
        Self {
            id: a.id,
            project_id: a.project_id,
            slot_id: a.slot_id,
            kind: a.kind,
            hash: a.hash.clone(),
            rel_path: a.rel_path.clone(),
            size_bytes: a.size_bytes,
            media_state: a.media_state,
            review_state: a.review_state,
            quality: a.quality,
            created_at: a.created_at,
            updated_at: a.updated_at,
        }
    }
}

impl From<Asset> for AssetResponse {
    fn from(a: Asset) -> Self {
        AssetResponse::from(&a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn asset_response_serializes_enums_as_snake_case() {
        let a = Asset::new(
            AssetId::from_uuid(Uuid::nil()),
            ProjectId::from_uuid(Uuid::nil()),
            None,
            AssetKind::Image,
            "hash",
            "a.png",
            1,
        )
        .unwrap();
        let json = serde_json::to_value(AssetResponse::from(&a)).unwrap();
        assert_eq!(json["kind"], "image");
        assert_eq!(json["media_state"], "ready");
        assert_eq!(json["review_state"], "pending");
        assert_eq!(json["quality"], "unchecked");
    }
}

/// 素材搜索条件（全部可选）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SearchAssetsQuery {
    /// 文件名/相对路径子串，大小写不敏感。
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub kind: Option<AssetKind>,
    #[serde(default)]
    pub review_state: Option<ReviewState>,
    #[serde(default)]
    pub quality: Option<Quality>,
    #[serde(default)]
    pub media_state: Option<MediaState>,
    /// `true` 只看回收站；默认排除回收站里的素材。
    #[serde(default)]
    pub trashed: Option<bool>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl SearchAssetsQuery {
    pub fn page_limit(&self) -> u32 {
        self.limit.unwrap_or(50).clamp(1, 200)
    }

    pub fn page_cursor(&self) -> Option<&str> {
        self.cursor.as_deref().filter(|s| !s.trim().is_empty())
    }
}

/// 彻底删除需要显式二次确认。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PurgeAssetRequest {
    #[serde(default)]
    pub confirm: bool,
}

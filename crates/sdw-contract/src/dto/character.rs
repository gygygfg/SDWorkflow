//! 角色卡 DTO：全局/工程作用域 + 只读内置标记。

use serde::{Deserialize, Serialize};

use sdw_domain::character::CharacterCard;
use sdw_domain::ids::{AssetId, CharacterId, ProjectId};
use sdw_domain::library::ResourceScope;

pub use sdw_domain::character::CharacterInput;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CharacterCardResponse {
    pub id: CharacterId,
    pub scope: ResourceScope,
    pub project_id: Option<ProjectId>,
    pub name: String,
    pub appearance: String,
    pub wardrobe: String,
    pub consistency: String,
    pub negative: String,
    pub ref_asset_ids: Vec<AssetId>,
    pub turnaround_asset_ids: Vec<AssetId>,
    pub thumbnail_asset_id: Option<AssetId>,
    /// 内置真实缩略图（随包发布；由 `/characters/:id/thumbnail` 提供）。
    #[serde(default)]
    pub has_thumbnail: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub builtin: bool,
    pub readonly: bool,
}

impl CharacterCardResponse {
    pub fn from_with_builtin(card: CharacterCard, builtin: bool) -> Self {
        Self {
            id: card.id,
            scope: card.scope,
            project_id: card.project_id,
            name: card.name,
            appearance: card.appearance,
            wardrobe: card.wardrobe,
            consistency: card.consistency,
            negative: card.negative,
            ref_asset_ids: card.ref_asset_ids,
            turnaround_asset_ids: card.turnaround_asset_ids,
            thumbnail_asset_id: card.thumbnail_asset_id,
            has_thumbnail: false,
            created_at: card.created_at,
            updated_at: card.updated_at,
            builtin,
            readonly: builtin,
        }
    }
}

impl From<CharacterCard> for CharacterCardResponse {
    fn from(card: CharacterCard) -> Self {
        Self::from_with_builtin(card, false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateCharacterRequest {
    #[serde(default)]
    pub scope: ResourceScope,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub card: CharacterInput,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ListCharactersQuery {
    #[serde(default)]
    pub scope: Option<ResourceScope>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

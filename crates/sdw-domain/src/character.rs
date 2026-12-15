//! 角色卡：项目级的「同一个人」描述，供提示词编译和分镜引用。
//!
//! 卡片只存文本和参考素材 id，不复制素材；参考素材必须属于同一工程。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{AssetId, CharacterId, ProjectId};

pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_APPEARANCE_CHARS: usize = 2000;
pub const MAX_WARDROBE_CHARS: usize = 1000;
pub const MAX_CONSISTENCY_CHARS: usize = 2000;
pub const MAX_NEGATIVE_CHARS: usize = 1000;
pub const MAX_REFS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CharacterCard {
    pub id: CharacterId,
    pub project_id: ProjectId,
    pub name: String,
    #[serde(default)]
    pub appearance: String,
    #[serde(default)]
    pub wardrobe: String,
    /// 一致性约束：发色/脸型/年龄/不能变的细节。
    #[serde(default)]
    pub consistency: String,
    #[serde(default)]
    pub negative: String,
    #[serde(default)]
    pub ref_asset_ids: Vec<AssetId>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 新建/更新角色卡时的用户输入。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CharacterInput {
    pub name: String,
    #[serde(default)]
    pub appearance: String,
    #[serde(default)]
    pub wardrobe: String,
    #[serde(default)]
    pub consistency: String,
    #[serde(default)]
    pub negative: String,
    #[serde(default)]
    pub ref_asset_ids: Vec<AssetId>,
}

impl CharacterCard {
    pub fn new(
        id: CharacterId,
        project_id: ProjectId,
        input: CharacterInput,
        now: i64,
    ) -> Result<Self, DomainError> {
        let card = Self {
            id,
            project_id,
            name: input.name.trim().to_string(),
            appearance: input.appearance.trim().to_string(),
            wardrobe: input.wardrobe.trim().to_string(),
            consistency: input.consistency.trim().to_string(),
            negative: input.negative.trim().to_string(),
            ref_asset_ids: input.ref_asset_ids,
            created_at: now,
            updated_at: now,
        };
        card.validate()?;
        Ok(card)
    }

    pub fn apply(&mut self, input: CharacterInput, now: i64) -> Result<(), DomainError> {
        self.name = input.name.trim().to_string();
        self.appearance = input.appearance.trim().to_string();
        self.wardrobe = input.wardrobe.trim().to_string();
        self.consistency = input.consistency.trim().to_string();
        self.negative = input.negative.trim().to_string();
        self.ref_asset_ids = input.ref_asset_ids;
        self.updated_at = now;
        self.validate()
    }

    pub fn validate(&self) -> Result<(), DomainError> {
        let name_chars = self.name.chars().count();
        if name_chars == 0 {
            return Err(DomainError::validation("角色名不能为空"));
        }
        if name_chars > MAX_NAME_CHARS {
            return Err(DomainError::validation(format!(
                "角色名最多 {MAX_NAME_CHARS} 字"
            )));
        }
        check_len(&self.appearance, MAX_APPEARANCE_CHARS, "外貌")?;
        check_len(&self.wardrobe, MAX_WARDROBE_CHARS, "服装")?;
        check_len(&self.consistency, MAX_CONSISTENCY_CHARS, "一致性约束")?;
        check_len(&self.negative, MAX_NEGATIVE_CHARS, "负面提示")?;
        if self.ref_asset_ids.len() > MAX_REFS {
            return Err(DomainError::validation(format!(
                "参考素材最多 {MAX_REFS} 个"
            )));
        }
        let mut unique = std::collections::HashSet::new();
        for id in &self.ref_asset_ids {
            if !unique.insert(*id) {
                return Err(DomainError::validation("参考素材不能重复"));
            }
        }
        Ok(())
    }
}

fn check_len(value: &str, max: usize, label: &str) -> Result<(), DomainError> {
    if value.chars().count() > max {
        return Err(DomainError::validation(format!("{label}最多 {max} 字")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn ids() -> (CharacterId, ProjectId) {
        (
            CharacterId::from_uuid(Uuid::nil()),
            ProjectId::from_uuid(Uuid::nil()),
        )
    }

    fn input() -> CharacterInput {
        CharacterInput {
            name: "  林昭 ".into(),
            appearance: "28 岁女性，黑色风衣".into(),
            wardrobe: "湿发贴脸".into(),
            consistency: "左眉有疤".into(),
            negative: "不要笑".into(),
            ref_asset_ids: vec![AssetId::new()],
        }
    }

    #[test]
    fn new_trims_and_validates() {
        let (id, project) = ids();
        let card = CharacterCard::new(id, project, input(), 1).unwrap();
        assert_eq!(card.name, "林昭");
        assert_eq!(card.appearance, "28 岁女性，黑色风衣");
        assert_eq!(card.ref_asset_ids.len(), 1);
        assert_eq!(card.created_at, 1);
        assert_eq!(card.updated_at, 1);
    }

    #[test]
    fn rejects_empty_name_and_too_many_refs() {
        let (id, project) = ids();
        let mut bad = input();
        bad.name = "   ".into();
        assert!(CharacterCard::new(id, project, bad, 1).is_err());

        let mut bad = input();
        bad.ref_asset_ids = (0..=MAX_REFS).map(|_| AssetId::new()).collect();
        assert!(CharacterCard::new(id, project, bad, 1).is_err());

        let mut bad = input();
        bad.ref_asset_ids = vec![AssetId::new(), AssetId::new()];
        bad.ref_asset_ids[1] = bad.ref_asset_ids[0];
        assert!(CharacterCard::new(id, project, bad, 1).is_err());
    }

    #[test]
    fn apply_updates_fields_and_timestamp() {
        let (id, project) = ids();
        let mut card = CharacterCard::new(id, project, input(), 1).unwrap();
        let mut next = input();
        next.name = "林昭（老年）".into();
        next.appearance = "60 岁".into();
        card.apply(next, 9).unwrap();
        assert_eq!(card.name, "林昭（老年）");
        assert_eq!(card.updated_at, 9);
        assert_eq!(card.created_at, 1);
    }

    #[test]
    fn roundtrips_json() {
        let (id, project) = ids();
        let card = CharacterCard::new(id, project, input(), 1).unwrap();
        let json = serde_json::to_string(&card).unwrap();
        let back: CharacterCard = serde_json::from_str(&json).unwrap();
        assert_eq!(back, card);
    }
}

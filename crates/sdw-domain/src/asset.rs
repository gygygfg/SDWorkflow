//! 素材聚合：生成/导入即入库，之后只通过标签表达状态。
//!
//! 这条规则来自 v1 的硬约束，v2 继续保留：素材行不原地覆盖；重新生成
//! 是新增版本（新 asset 行 + 同一 slot_id），旧行标 superseded。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{AssetId, ProjectId, SlotId};
use crate::time::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AssetKind {
    Image,
    Video,
    Audio,
    Text,
    Other,
}

impl AssetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Text => "text",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "image" => Ok(Self::Image),
            "video" => Ok(Self::Video),
            "audio" => Ok(Self::Audio),
            "text" => Ok(Self::Text),
            "other" => Ok(Self::Other),
            other => Err(DomainError::validation(format!("未知素材类型: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum MediaState {
    Ready,
    Missing,
}

impl MediaState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Missing => "missing",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "ready" => Ok(Self::Ready),
            "missing" => Ok(Self::Missing),
            other => Err(DomainError::validation(format!("未知媒体状态: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ReviewState {
    Pending,
    Approved,
    Rejected,
    Rework,
}

impl ReviewState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Rework => "rework",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "pending" => Ok(Self::Pending),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            "rework" => Ok(Self::Rework),
            other => Err(DomainError::validation(format!("未知审阅状态: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum Quality {
    Unchecked,
    Pass,
    Warn,
    Fail,
}

impl Quality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Pass => "pass",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "unchecked" => Ok(Self::Unchecked),
            "pass" => Ok(Self::Pass),
            "warn" => Ok(Self::Warn),
            "fail" => Ok(Self::Fail),
            other => Err(DomainError::validation(format!("未知质量状态: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Asset {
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

impl Asset {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: AssetId,
        project_id: ProjectId,
        slot_id: Option<SlotId>,
        kind: AssetKind,
        hash: impl Into<String>,
        rel_path: impl Into<String>,
        size_bytes: u64,
    ) -> Result<Self, DomainError> {
        let hash = hash.into();
        let rel_path = rel_path.into();
        if hash.trim().is_empty() {
            return Err(DomainError::validation("素材哈希不能为空"));
        }
        if rel_path.trim().is_empty() {
            return Err(DomainError::validation("素材路径不能为空"));
        }
        let now = now_ms();
        Ok(Self {
            id,
            project_id,
            slot_id,
            kind,
            hash,
            rel_path,
            size_bytes,
            media_state: MediaState::Ready,
            review_state: ReviewState::Pending,
            quality: Quality::Unchecked,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn mark_missing(&mut self) -> Result<(), DomainError> {
        if self.media_state == MediaState::Missing {
            return Err(DomainError::conflict("素材已经是缺失状态"));
        }
        self.media_state = MediaState::Missing;
        self.updated_at = now_ms();
        Ok(())
    }

    pub fn restore_media(&mut self) -> Result<(), DomainError> {
        if self.media_state == MediaState::Ready {
            return Err(DomainError::conflict("素材媒体已经可用"));
        }
        self.media_state = MediaState::Ready;
        self.updated_at = now_ms();
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AssetLabel {
    pub key: String,
    pub value: String,
    pub source: String,
    pub created_at: i64,
    pub removed_at: Option<i64>,
}

impl AssetLabel {
    pub fn new(
        key: impl Into<String>,
        value: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let key = key.into();
        let value = value.into();
        let source = source.into();
        if key.trim().is_empty() || value.trim().is_empty() {
            return Err(DomainError::validation("标签的 key/value 不能为空"));
        }
        Ok(Self {
            key,
            value,
            source,
            created_at: now_ms(),
            removed_at: None,
        })
    }

    pub fn remove(&mut self) -> Result<(), DomainError> {
        if self.removed_at.is_some() {
            return Err(DomainError::conflict("标签已经移除"));
        }
        self.removed_at = Some(now_ms());
        Ok(())
    }

    pub fn is_active(&self) -> bool {
        self.removed_at.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn asset() -> Asset {
        Asset::new(
            AssetId::from_uuid(Uuid::nil()),
            ProjectId::from_uuid(Uuid::nil()),
            None,
            AssetKind::Image,
            "abc",
            "assets/abc.png",
            10,
        )
        .unwrap()
    }

    #[test]
    fn asset_starts_ready_pending_unchecked() {
        let a = asset();
        assert_eq!(a.media_state, MediaState::Ready);
        assert_eq!(a.review_state, ReviewState::Pending);
        assert_eq!(a.quality, Quality::Unchecked);
    }

    #[test]
    fn missing_and_restore_are_not_idempotent() {
        let mut a = asset();
        assert!(a.restore_media().is_err());
        a.mark_missing().unwrap();
        assert_eq!(a.media_state, MediaState::Missing);
        assert!(a.mark_missing().is_err());
        a.restore_media().unwrap();
        assert_eq!(a.media_state, MediaState::Ready);
    }

    #[test]
    fn labels_are_append_only() {
        let mut label = AssetLabel::new("quality", "pass", "autocheck").unwrap();
        assert!(label.is_active());
        label.remove().unwrap();
        assert!(!label.is_active());
        assert!(label.remove().is_err());
    }

    #[test]
    fn invalid_asset_fields_are_rejected() {
        let id = AssetId::from_uuid(Uuid::nil());
        let pid = ProjectId::from_uuid(Uuid::nil());
        assert!(Asset::new(id, pid, None, AssetKind::Image, " ", "a.png", 1).is_err());
        assert!(Asset::new(id, pid, None, AssetKind::Image, "h", " ", 1).is_err());
    }

    #[test]
    fn enums_roundtrip() {
        for kind in [
            AssetKind::Image,
            AssetKind::Video,
            AssetKind::Audio,
            AssetKind::Text,
            AssetKind::Other,
        ] {
            assert_eq!(AssetKind::parse(kind.as_str()).unwrap(), kind);
        }
        for state in [MediaState::Ready, MediaState::Missing] {
            assert_eq!(MediaState::parse(state.as_str()).unwrap(), state);
        }
        for state in [
            ReviewState::Pending,
            ReviewState::Approved,
            ReviewState::Rejected,
            ReviewState::Rework,
        ] {
            assert_eq!(ReviewState::parse(state.as_str()).unwrap(), state);
        }
        for q in [
            Quality::Unchecked,
            Quality::Pass,
            Quality::Warn,
            Quality::Fail,
        ] {
            assert_eq!(Quality::parse(q.as_str()).unwrap(), q);
        }
    }
}

//! 审阅动作。状态事实源是 `asset_label(review=...)`；`asset.review_state` 只做列表缓存。

use serde::{Deserialize, Serialize};

use crate::asset::{Asset, ReviewState};
use crate::error::DomainError;
use crate::ids::AssetId;
use crate::time::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ReviewAction {
    Approve,
    Reject,
    Rework,
}

impl ReviewAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::Rework => "rework",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "approve" => Ok(Self::Approve),
            "reject" => Ok(Self::Reject),
            "rework" => Ok(Self::Rework),
            other => Err(DomainError::validation(format!("未知审阅动作: {other}"))),
        }
    }

    pub fn target_state(self) -> ReviewState {
        match self {
            Self::Approve => ReviewState::Approved,
            Self::Reject => ReviewState::Rejected,
            Self::Rework => ReviewState::Rework,
        }
    }

    pub fn requires_note(self) -> bool {
        !matches!(self, Self::Approve)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReviewNote {
    pub asset_id: AssetId,
    pub action: ReviewAction,
    pub note: String,
    pub created_at: i64,
}

impl ReviewNote {
    pub fn new(
        asset_id: AssetId,
        action: ReviewAction,
        note: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let note = note.into().trim().to_string();
        if action.requires_note() && note.is_empty() {
            return Err(DomainError::validation("打回/返工必须填写原因"));
        }
        Ok(Self {
            asset_id,
            action,
            note,
            created_at: now_ms(),
        })
    }
}

impl Asset {
    pub fn apply_review(
        &mut self,
        action: ReviewAction,
        note: &str,
    ) -> Result<ReviewNote, DomainError> {
        let target = action.target_state();
        if self.review_state == target {
            return Err(DomainError::conflict(format!(
                "素材已经是 {} 状态",
                target.as_str()
            )));
        }
        let review_note = ReviewNote::new(self.id, action, note)?;
        self.review_state = target;
        self.updated_at = now_ms();
        Ok(review_note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetKind;
    use crate::ids::ProjectId;
    use uuid::Uuid;

    fn asset() -> Asset {
        Asset::new(
            AssetId::from_uuid(Uuid::nil()),
            ProjectId::from_uuid(Uuid::nil()),
            None,
            AssetKind::Image,
            "h",
            "a.png",
            1,
        )
        .unwrap()
    }

    #[test]
    fn approve_requires_no_note_and_changes_state() {
        let mut a = asset();
        let note = a.apply_review(ReviewAction::Approve, "").unwrap();
        assert_eq!(a.review_state, ReviewState::Approved);
        assert_eq!(note.action, ReviewAction::Approve);
    }

    #[test]
    fn reject_and_rework_require_note() {
        let mut a = asset();
        assert!(a.apply_review(ReviewAction::Reject, "  ").is_err());
        assert!(a.apply_review(ReviewAction::Rework, "").is_err());
        a.apply_review(ReviewAction::Reject, "构图不对").unwrap();
        assert_eq!(a.review_state, ReviewState::Rejected);
    }

    #[test]
    fn same_state_is_conflict() {
        let mut a = asset();
        a.apply_review(ReviewAction::Approve, "").unwrap();
        assert!(a.apply_review(ReviewAction::Approve, "").is_err());
    }

    #[test]
    fn actions_roundtrip() {
        for action in [
            ReviewAction::Approve,
            ReviewAction::Reject,
            ReviewAction::Rework,
        ] {
            assert_eq!(ReviewAction::parse(action.as_str()).unwrap(), action);
        }
        assert!(ReviewAction::parse("nope").is_err());
    }
}

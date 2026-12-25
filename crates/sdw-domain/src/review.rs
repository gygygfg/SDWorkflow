//! 审阅动作。状态事实源是 `asset_label(review=...)`；`asset.review_state` 只做列表缓存。

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReviewNote {
    pub asset_id: AssetId,
    pub action: ReviewAction,
    pub note: String,
    pub parameters: Option<Value>,
    pub created_at: i64,
}

impl ReviewNote {
    pub fn new(
        asset_id: AssetId,
        action: ReviewAction,
        note: impl Into<String>,
    ) -> Result<Self, DomainError> {
        Self::with_parameters(asset_id, action, note, None)
    }

    pub fn with_parameters(
        asset_id: AssetId,
        action: ReviewAction,
        note: impl Into<String>,
        parameters: Option<Value>,
    ) -> Result<Self, DomainError> {
        let note = note.into().trim().to_string();
        let parameters = validate_rework_parameters(action, parameters)?;
        Ok(Self {
            asset_id,
            action,
            note,
            parameters,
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
        self.apply_review_with_parameters(action, note, None)
    }

    pub fn apply_review_with_parameters(
        &mut self,
        action: ReviewAction,
        note: &str,
        parameters: Option<Value>,
    ) -> Result<ReviewNote, DomainError> {
        let target = action.target_state();
        // 修改可以重复提交：每次都会新建一个修订作业，不能因为素材已处于
        // rework 状态就拒绝（例如上一次修改作业失败后再次提交）。
        if self.review_state == target && action != ReviewAction::Rework {
            return Err(DomainError::conflict(format!(
                "素材已经是 {} 状态",
                target.as_str()
            )));
        }
        let review_note = ReviewNote::with_parameters(self.id, action, note, parameters)?;
        self.review_state = target;
        self.updated_at = now_ms();
        Ok(review_note)
    }
}

pub fn validate_rework_parameters(
    action: ReviewAction,
    parameters: Option<Value>,
) -> Result<Option<Value>, DomainError> {
    let Some(parameters) = parameters.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    if action != ReviewAction::Rework {
        return Err(DomainError::validation("只有修改可以设置详细参数"));
    }
    let Some(object) = parameters.as_object() else {
        return Err(DomainError::validation("修改详细参数必须是 JSON 对象"));
    };
    if object.is_empty() {
        return Ok(None);
    }
    for (key, value) in object {
        validate_known_parameter(key, value)?;
    }
    let encoded = serde_json::to_vec(&parameters)
        .map_err(|error| DomainError::validation(format!("修改参数无法编码: {error}")))?;
    if encoded.len() > 64 * 1024 {
        return Err(DomainError::validation("修改详细参数不能超过 64 KB"));
    }
    validate_depth(&parameters, 0)?;
    Ok(Some(parameters))
}

fn validate_known_parameter(key: &str, value: &Value) -> Result<(), DomainError> {
    let positive_u64 = |min: u64, max: u64| -> Result<(), DomainError> {
        let raw = value
            .as_u64()
            .ok_or_else(|| DomainError::validation(format!("修改参数 {key} 必须是整数")))?;
        if !(min..=max).contains(&raw) {
            return Err(DomainError::validation(format!(
                "修改参数 {key} 必须在 {min}–{max} 之间"
            )));
        }
        Ok(())
    };
    match key {
        "width" | "height" => positive_u64(1, 8192),
        "n" | "count" => positive_u64(1, 64),
        "fps" => positive_u64(1, 120),
        "steps" => positive_u64(1, 10_000),
        "seed" => {
            if value.as_u64().is_none() {
                return Err(DomainError::validation("修改参数 seed 必须是非负整数"));
            }
            Ok(())
        }
        "duration_s" | "seconds" => {
            let seconds = value
                .as_f64()
                .ok_or_else(|| DomainError::validation(format!("修改参数 {key} 必须是数字")))?;
            if !(0.1..=3600.0).contains(&seconds) {
                return Err(DomainError::validation(format!(
                    "修改参数 {key} 必须在 0.1–3600 秒之间"
                )));
            }
            Ok(())
        }
        "cfg" => {
            let cfg = value
                .as_f64()
                .ok_or_else(|| DomainError::validation("修改参数 cfg 必须是数字"))?;
            if !cfg.is_finite() || cfg <= 0.0 || cfg > 100.0 {
                return Err(DomainError::validation("修改参数 cfg 必须在 0–100 之间"));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_depth(value: &Value, depth: usize) -> Result<(), DomainError> {
    if depth > 8 {
        return Err(DomainError::validation("修改详细参数嵌套层级不能超过 8"));
    }
    match value {
        Value::Array(items) => {
            for item in items {
                validate_depth(item, depth + 1)?;
            }
        }
        Value::Object(object) => {
            for item in object.values() {
                validate_depth(item, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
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
    fn reject_and_rework_accept_empty_note() {
        let mut a = asset();
        let note = a.apply_review(ReviewAction::Reject, "  ").unwrap();
        assert!(note.note.is_empty());
        assert_eq!(a.review_state, ReviewState::Rejected);
        let mut b = asset();
        let note = b.apply_review(ReviewAction::Rework, "").unwrap();
        assert!(note.note.is_empty());
        assert_eq!(b.review_state, ReviewState::Rework);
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

    #[test]
    fn rework_can_be_resubmitted_while_approve_same_state_is_conflict() {
        let mut a = asset();
        a.apply_review(ReviewAction::Rework, "第一次修改").unwrap();
        let note = a
            .apply_review_with_parameters(
                ReviewAction::Rework,
                "第二次修改",
                Some(serde_json::json!({ "width": 1280 })),
            )
            .unwrap();
        assert_eq!(a.review_state, ReviewState::Rework);
        assert_eq!(note.note, "第二次修改");
        assert_eq!(note.parameters.unwrap()["width"], 1280);

        a.apply_review(ReviewAction::Approve, "").unwrap();
        assert!(a.apply_review(ReviewAction::Approve, "").is_err());
    }

    #[test]
    fn rework_parameters_are_validated_and_preserved() {
        let mut a = asset();
        let note = a
            .apply_review_with_parameters(
                ReviewAction::Rework,
                "重画手部",
                Some(serde_json::json!({
                    "prompt": "fix hands",
                    "width": 1920,
                    "height": 1080,
                    "fps": 24,
                    "duration_s": 6.5,
                    "steps": 30
                })),
            )
            .unwrap();
        assert_eq!(note.parameters.unwrap()["width"], 1920);

        let mut b = asset();
        assert!(b
            .apply_review_with_parameters(
                ReviewAction::Rework,
                "重画",
                Some(serde_json::json!({"width": 0})),
            )
            .is_err());
        assert!(a
            .apply_review_with_parameters(
                ReviewAction::Approve,
                "",
                Some(serde_json::json!({"width": 1024})),
            )
            .is_err());
    }
}
